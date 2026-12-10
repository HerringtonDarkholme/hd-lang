//! The module builder's output validates and has the entry exports.

use hd_base::Hash128;
use hd_wasm::testing::{define_runtime, runtime};

use hd_wasm::testing::boundary::{LEnum, LList, LTy};
use hd_wasm::testing::module::{Module, Sym, Val};
use hd_wasm::testing::rt::{Elem, Helper};

fn validate(wasm: &[u8]) {
    let mut v = wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all());
    v.validate_all(wasm).expect("valid module");
}

/// An entry with nothing to run: `hd.init` and `hd.poll` over an empty
/// `main`, the exchange buffer exported as `hd.x`, and the heap as a
/// second memory.
#[test]
fn an_empty_entry_links_two_memories_and_the_entry_exports() {
    let mut m = Module::default();
    let main = Hash128(7);
    let main_func = m.func("main", vec![], vec![]);
    m.define(Sym::Inst(main), main_func);
    m.export("hd.init", Sym::Helper(Helper::EntryInit { inits: vec![] }));
    m.export(
        "hd.poll",
        Sym::Helper(Helper::EntryPoll {
            providers: vec![],
            main,
            results: 0,
            report: None,
            then: vec![],
            bang: None,
            context: None,
        }),
    );
    let wasm = m.finish().expect("link");
    validate(&wasm);
    let mut memories = 0;
    let mut exports = Vec::new();
    for payload in wasmparser::Parser::new(0).parse_all(&wasm) {
        match payload.expect("payload") {
            wasmparser::Payload::MemorySection(r) => memories += r.count(),
            wasmparser::Payload::ExportSection(r) => {
                for e in r {
                    exports.push(e.expect("export").name.to_owned());
                }
            }
            _ => {}
        }
    }
    assert_eq!(memories, 2);
    assert_eq!(exports, ["hd.init", "hd.poll", "hd.x"]);
}

/// A function of more parameters and results than `wide::WIDTH`, called
/// directly and through the table, early return included, lowers to frames
/// on the shadow stack: the module validates, no function type is wider
/// than the bound, and stack frames share the heap memory.
#[test]
fn wide_signatures_pass_through_the_shadow_stack() {
    use hd_wasm::testing::op::Op as I;
    let n = u32::try_from(hd_wasm::testing::wide::WIDTH).expect("width") + 36;
    let vals = vec![Val::I32; n as usize];
    let wide = Sym::Inst(Hash128(9));
    // Returns its arguments reversed, early when the first is zero.
    let mut m = Module::default();
    let mut w = m.func("wide", vals.clone(), vals.clone());
    w.get(0);
    w.op(I::I32Eqz);
    w.op(I::If(wasm_encoder::BlockType::Empty));
    for k in (0..n).rev() {
        w.get(k);
    }
    w.op(I::Return);
    w.op(I::End);
    for k in (0..n).rev() {
        w.get(k);
    }
    m.define(wide.clone(), w);
    let main = Hash128(7);
    let mut f = m.func("main", vec![], vec![]);
    for indirect in [false, true] {
        for k in 0..n {
            f.i32(i32::try_from(k).expect("k"));
        }
        if indirect {
            f.table_slot(wide.clone());
            f.call_indirect(vals.clone(), vals.clone());
        } else {
            f.call(wide.clone());
        }
        for _ in 0..n {
            f.op(I::Drop);
        }
    }
    m.define(Sym::Inst(main), f);
    m.export("hd.init", Sym::Inst(main));
    let wasm = m.finish().expect("link");
    validate(&wasm);
    let mut memories = 0;
    for payload in wasmparser::Parser::new(0).parse_all(&wasm) {
        match payload.expect("payload") {
            wasmparser::Payload::MemorySection(r) => memories += r.count(),
            wasmparser::Payload::TypeSection(r) => {
                for t in r.into_iter_err_on_gc_types() {
                    let t = t.expect("type");
                    assert!(t.params().len() <= hd_wasm::testing::wide::WIDTH);
                    assert!(t.results().len() <= hd_wasm::testing::wide::WIDTH);
                }
            }
            _ => {}
        }
    }
    assert_eq!(memories, 2);
}

/// Static data is placed once per content, aligned, from `STATIC_BASE`,
/// the most aligned first, and the same slots make one vtable.
#[test]
fn static_bytes_and_vtables_are_shared_by_content() {
    let mut m = Module::default();
    let a = m.static_bytes(b"abc", 1);
    let b = m.static_bytes(b"xy", 8);
    assert_eq!(m.static_address(b), hd_wasm::testing::module::STATIC_BASE);
    assert_eq!(
        m.static_address(a),
        hd_wasm::testing::module::STATIC_BASE + 2
    );
    assert_eq!(m.static_bytes(b"abc", 1), a);
    let host = || {
        Sym::Helper(Helper::HostCold {
            module: "hd:Console".into(),
            method: "write_line".into(),
            args: vec![hd_wasm::testing::task::HostArg::Str],
            area: string_area(),
            counts: Box::new(hd_wasm::testing::rt::HostCounts {
                borrowed: string_area().parts,
                owned: Vec::new(),
            }),
            res: hd_wasm::testing::task::HostRes::Tags,
        })
    };
    let v = m.vtable(vec![host(), host()]);
    assert_eq!(m.vtable(vec![host(), host()]), v);
    assert_ne!(m.vtable(vec![host()]), v);
}

/// A partial vtable word cannot become a table-slot relocation.
#[test]
fn unaligned_vtable_words_stay_loads_while_aligned_slots_fold() {
    use hd_base::SliceSort as _;
    use hd_wasm::testing::module::{HEAP, Ins, mem};
    use hd_wasm::testing::op::Op;
    let mut module = Module::default();
    module.facts_mut().optimized = true;
    let target = Sym::Inst(Hash128(200));
    let mut function = module.func("target", vec![], vec![Val::I32]);
    function.i32(7);
    module.define(target.clone(), function);
    let table = module.vtable(vec![target]);
    for offset in 0..4u64 {
        let name = format!("word_{offset}");
        let key = Sym::Inst(Hash128(201 + u128::from(offset)));
        let mut function = module.func(&name, vec![], vec![Val::I32]);
        function.push(Ins::VTable(table));
        function.op(Op::I32Load(mem(HEAP, offset, 2)));
        module.define(key.clone(), function);
        module.export(&name, key);
    }
    let wasm = module.finish().expect("vtable reads encode");
    validate(&wasm);
    let mut loads = Vec::new();
    for payload in wasmparser::Parser::new(0).parse_all(&wasm) {
        if let wasmparser::Payload::CodeSectionEntry(body) = payload.expect("payload") {
            for operation in body.get_operators_reader().expect("operators") {
                if let wasmparser::Operator::I32Load { memarg } = operation.expect("operator") {
                    loads.push(memarg.offset);
                }
            }
        }
    }
    loads.sort_stable();
    assert_eq!(loads, [1, 2, 3]);
}

/// Cost Model (#1553): requesting n distinct vtables, then each again,
/// compares O(n) tables, not one per earlier table, and a request for a
/// table already built returns the first one.
#[test]
fn vtable_requests_compare_a_linear_number_of_tables() {
    let mut m = Module::default();
    let n = 5_000_u32;
    let slot = |k: u32| {
        Sym::Import(hd_wasm::testing::module::Import::new(
            "hd:T",
            &format!("m{k}"),
            &[],
            &[],
        ))
    };
    let first: Vec<usize> = (0..n).map(|k| m.vtable(vec![slot(k)])).collect();
    assert_eq!(m.vtable_compares, 0, "distinct tables meet no equal hash");
    for k in 0..n {
        assert_eq!(m.vtable(vec![slot(k)]), first[k as usize]);
    }
    assert_eq!(
        m.vtable_compares, n as usize,
        "one comparison per repeated request"
    );
    // A reserved table filled with an existing table's content keeps the
    // first table the one a later request finds.
    let reserved = m.vtable_reserve();
    let built = m.vtable(vec![slot(7)]);
    let k = reserved.fill(&mut m, built);
    assert_ne!(k, first[7]);
    assert_eq!(m.vtable(vec![slot(7)]), first[7]);
}

/// Every runtime helper an instance or a vtable names is built, and the
/// module with all of them validates: the panics, the buffer copy, the
/// bump allocation, integer text, string equality, the forbidden-context
/// check and a host provider's cold call and poll through the table.
#[test]
fn every_runtime_helper_validates() {
    let mut m = Module::default();
    let main = Hash128(9);
    let mut f = m.func("main", vec![Val::I32; 4], vec![]);
    for h in [
        Helper::Panic("explicit-panic: x".into()),
        Helper::ForbidCheck,
    ] {
        f.helper(h);
    }
    f.i32(0);
    f.i32(0);
    f.helper(Helper::PanicStr);
    for _ in 0..4 {
        f.i32(0);
    }
    f.helper(Helper::PanicWith);
    f.i32(0);
    f.i32(0);
    f.helper(Helper::ToBuf);
    f.op(hd_wasm::testing::op::Op::Drop);
    f.i32(8);
    f.helper(Helper::Alloc);
    f.op(hd_wasm::testing::op::Op::Drop);
    for signed in [false, true] {
        f.op(hd_wasm::testing::op::Op::I64Const(-5));
        f.i32(20);
        f.helper(Helper::Str);
        f.helper(Helper::FmtInt { signed });
        f.op(hd_wasm::testing::op::Op::Drop);
        f.op(hd_wasm::testing::op::Op::Drop);
    }
    for _ in 0..4 {
        f.i32(0);
    }
    f.helper(Helper::StrEq);
    f.op(hd_wasm::testing::op::Op::Drop);
    m.define(Sym::Inst(main), f);
    let console = m.vtable(vec![Sym::Helper(Helper::HostCold {
        module: "hd:Console".into(),
        method: "write_line".into(),
        args: vec![hd_wasm::testing::task::HostArg::Str],
        area: string_area(),
        counts: Box::new(hd_wasm::testing::rt::HostCounts {
            borrowed: string_area().parts,
            owned: Vec::new(),
        }),
        res: hd_wasm::testing::task::HostRes::Tags,
    })]);
    // A host call of every boundary type, in both directions, and a
    // waiting one through a handle's slot.
    let every = every_boundary_type();
    let call = Helper::HostCall {
        module: "hd:Probe".into(),
        method: "echo".into(),
        args: vec![
            hd_wasm::testing::task::HostArg::Scalar(Val::I64),
            hd_wasm::testing::task::HostArg::Buf(every.clone()),
        ],
        result: hd_wasm::testing::boundary::CallRes::Buf(every.clone()),
        owned: None,
    };
    let mut params = vec![Val::I64];
    params.extend(every.vals());
    let leaf = Helper::HostCold {
        module: "hd:Probe".into(),
        method: "wait".into(),
        args: vec![
            hd_wasm::testing::task::HostArg::Scalar(Val::I32),
            hd_wasm::testing::task::HostArg::Buf(LTy::Str),
        ],
        area: Elem {
            size: 12,
            leaves: vec![word(0), word(4), word(8)],
            counted: hd_wasm::testing::rt::Counted::None,
            parts: vec![],
            cyclic: false,
            leaf: false,
        },
        counts: Box::new(hd_wasm::testing::rt::HostCounts {
            borrowed: Vec::new(),
            owned: Vec::new(),
        }),
        res: hd_wasm::testing::task::HostRes::Buf(every.clone()),
    };
    let probe = m.vtable(vec![
        Sym::Helper(call),
        Sym::Helper(Helper::HandleSlot {
            inner: Box::new(leaf),
            params: vec![Val::I32, Val::I32],
            ctx: false,
            results: vec![Val::I32],
        }),
    ]);
    m.export("hd.init", Sym::Helper(Helper::EntryInit { inits: vec![] }));
    m.export(
        "hd.poll",
        Sym::Helper(Helper::EntryPoll {
            providers: [console, probe]
                .map(|vtable| hd_wasm::testing::rt::RootProvider {
                    key: 0,
                    supers: Vec::new(),
                    vtable,
                    wrap: None,
                    owned: false,
                })
                .to_vec(),
            main,
            results: 0,
            report: None,
            then: vec![],
            bang: None,
            context: None,
        }),
    );
    validate(&m.finish().expect("link"));
}

/// A 4-byte `i32` leaf at `offset`.
fn word(offset: u32) -> hd_wasm::testing::layout::Leaf {
    hd_wasm::testing::layout::Leaf {
        offset,
        val: Val::I32,
        bytes: 4,
        signed: false,
    }
}

/// A leaf frame's area of one string argument.
fn string_area() -> Elem {
    Elem {
        size: 8,
        leaves: vec![word(0), word(4)],
        counted: hd_wasm::testing::rt::Counted::Address {
            index: 0,
            known: false,
        },
        parts: vec![(
            0,
            hd_wasm::testing::rt::Counted::Address {
                index: 0,
                known: false,
            },
        )],
        cyclic: false,
        leaf: false,
    }
}

/// `Shape: Circle(f64); Rect(f64, f64); Tri(i32, i32, i32); Empty`:
/// `Rect` puts its first `f64`'s halves in `Tri`'s `i32`s at 8 and 12,
/// so the values store in any order.
#[test]
fn a_variant_writes_the_bytes_it_shares_with_another() {
    let f64m = hd_wasm::testing::layout::Mem::one(Val::F64, 8, false);
    let i32m = hd_wasm::testing::layout::Mem::one(Val::I32, 4, false);
    let shape = hd_wasm::testing::layout::flat_of(&[
        vec![f64m.clone()],
        vec![f64m.clone(), f64m],
        vec![i32m.clone(), i32m.clone(), i32m],
        vec![],
    ])
    // ruled out: past the value-size limit; six scalars fit.
    .expect("fits");
    let rect = hd_wasm::testing::layout::variant_steps(&shape, 1);
    assert!(rect[2].is_some() && rect[4].is_some() && rect[1].is_none());
}

/// A record of every kind of boundary type the codecs build.
fn every_boundary_type() -> LTy {
    let string = hd_wasm::testing::layout::Mem::string();
    let int = hd_wasm::testing::layout::Mem::one(Val::I64, 8, false);
    let opt = LTy::Enum(Box::new(LEnum {
        // ruled out: past the value-size limit; a few scalars fit.
        layout: Box::new(
            hd_wasm::testing::layout::flat_of(&[vec![], vec![string], vec![int]]).expect("fits"),
        ),
        variants: vec![
            vec![],
            vec![LTy::Str],
            vec![LTy::Int {
                bits: 64,
                signed: true,
            }],
        ],
    }));
    LTy::Record(vec![
        LTy::Void,
        LTy::Int {
            bits: 8,
            signed: false,
        },
        LTy::Int {
            bits: 16,
            signed: true,
        },
        LTy::Int {
            bits: 1,
            signed: false,
        },
        LTy::F32,
        LTy::F64,
        LTy::Str,
        LTy::Bytes,
        LTy::List(Box::new(LList {
            elem: Elem {
                size: 8,
                leaves: vec![word(0), word(4)],
                counted: hd_wasm::testing::rt::Counted::None,
                parts: vec![],
                cyclic: false,
                leaf: false,
            },
            ty: LTy::Str,
        })),
        opt,
    ])
}

#[test]
fn instruction_origins_do_not_change_bytes_and_offsets_match_operators() {
    for helper in [Helper::CanCancel] {
        let make = |tracked: bool| {
            let mut m = Module::default();
            m.facts_mut().track_origins = tracked;
            let mut f = m.func("mapped", vec![Val::I32], vec![Val::I32]);
            if tracked {
                f.origins = Some(Vec::new());
                f.origin_item = Some("app/main/mapped".into());
                f.origin_root = Some(99);
            }
            f.origin_at = Some(11);
            f.call(Sym::Helper(helper.clone()));
            m.define(Sym::Inst(Hash128(7)), f);
            m.export("mapped", Sym::Inst(Hash128(7)));
            m
        };
        let plain = make(false).finish().expect("ordinary module");
        let mapped = make(true).finish_with_origins().expect("mapped module");
        assert_eq!(plain, mapped.wasm);
        validate(&mapped.wasm);
        let mut index = 0;
        for payload in wasmparser::Parser::new(0).parse_all(&mapped.wasm) {
            match payload.unwrap() {
                wasmparser::Payload::ImportSection(imports) => {
                    for import in imports.into_imports() {
                        if matches!(import.unwrap().ty, wasmparser::TypeRef::Func(_)) {
                            index += 1;
                        }
                    }
                }
                wasmparser::Payload::CodeSectionEntry(body) => {
                    let source = mapped
                        .functions
                        .iter()
                        .find(|f| f.index == index)
                        .expect("function map");
                    let start = body.range().start;
                    let mut reader = body.get_operators_reader().unwrap();
                    let mut offsets = Vec::new();
                    while !reader.eof() {
                        offsets.push(u32::try_from(reader.original_position() - start).unwrap());
                        reader.read().unwrap();
                    }
                    assert_eq!(
                        offsets,
                        source
                            .instructions
                            .iter()
                            .map(|i| i.offset)
                            .collect::<Vec<_>>()
                    );
                    assert_eq!(source.before_opt.last(), Some(&Some(11)));
                    // `CanCancel` folds to a constant.
                    assert_eq!(source.instructions.first().unwrap().origin, Some(11));
                    assert_eq!(source.instructions.last().unwrap().origin, Some(99));
                    index += 1;
                }
                _ => {}
            }
        }
    }
}

/// Count code is labeled per source instruction: each instruction that
/// came from TIR instruction `k` gets one token naming `k` and the site,
/// and one emitted with no source position stays unlabeled rather than
/// being charged to another statement.
#[test]
fn count_labels_skip_instructions_with_no_source() {
    let m = Module::default();
    let mut f = m.func("counted", vec![], vec![]);
    f.origins = Some(Vec::new());
    f.set_origin_source_len(5);
    let start = f.body.len();
    f.origin_at = Some(2);
    f.i32(0);
    f.origin_at = None;
    f.i32(1);
    f.origin_at = Some(2);
    f.op(hd_wasm::testing::op::Op::I32Add);
    f.op(hd_wasm::testing::op::Op::Drop);
    f.note_count(
        start,
        5,
        hd_wasm::views::CountAction::Retain,
        "Node",
        Some(hd_tir::own::Reason::Stored),
    );
    // The site's token is the first past the 5 source instructions.
    assert_eq!(f.origins, Some(vec![Some(5), None, Some(5), Some(5)]));
    assert_eq!(f.source_origin(Some(5)), Some(2));
    assert_eq!(
        f.count_origin(5).map(|n| (n.subject.as_str(), n.site)),
        Some(("Node", 0))
    );
}

/// The cold paths are calls through the table (`Func::cold_helper`): from
/// a function that changes a list, pushes onto one and panics with a
/// formatted message, direct calls reach none of the copy, growth and
/// formatting helpers, and the direct calls among the helpers have no
/// cycle (#165): V8 inlines direct calls without call feedback, and an
/// unrolled cycle filled a hot caller's budget.
#[test]
fn cold_paths_are_no_direct_calls() {
    let mut m = Module::default();
    let main = Hash128(11);
    let elem = string_area();
    let mut f = m.func("main", vec![], vec![]);
    let l = f.local(Val::I32);
    f.get(l);
    f.helper(Helper::ListUnique { elem: elem.clone() });
    f.op(hd_wasm::testing::op::Op::Drop);
    f.get(l);
    f.cold_helper(Helper::ListGrow { elem }, vec![Val::I32], vec![Val::I32]);
    f.op(hd_wasm::testing::op::Op::Drop);
    f.helper(Helper::Panic("index-out-of-bounds: x".into()));
    for _ in 0..4 {
        f.get(l);
    }
    f.helper(Helper::PanicWith);
    m.define(Sym::Inst(main), f);
    m.export("hd.init", Sym::Helper(Helper::EntryInit { inits: vec![] }));
    m.export(
        "hd.poll",
        Sym::Helper(Helper::EntryPoll {
            providers: vec![],
            main,
            results: 0,
            report: None,
            then: vec![],
            bang: None,
            context: None,
        }),
    );
    let wasm = m.finish().expect("link");
    validate(&wasm);
    // Each defined function's name and the functions it calls directly.
    let (mut imports, mut names, mut calls) = (0, Vec::new(), Vec::new());
    for payload in wasmparser::Parser::new(0).parse_all(&wasm) {
        match payload.expect("payload") {
            wasmparser::Payload::ImportSection(r) => {
                for i in r.into_imports() {
                    if matches!(i.expect("import").ty, wasmparser::TypeRef::Func(_)) {
                        imports += 1;
                    }
                }
            }
            wasmparser::Payload::CodeSectionEntry(body) => {
                let mut out = Vec::new();
                let mut ops = body.get_operators_reader().expect("operators");
                while !ops.eof() {
                    if let wasmparser::Operator::Call { function_index } = ops.read().expect("op") {
                        out.extend(function_index.checked_sub(imports));
                    }
                }
                calls.push(out);
            }
            wasmparser::Payload::CustomSection(c) if c.name() == "name" => {
                let wasmparser::KnownCustom::Name(r) = c.as_known() else {
                    continue;
                };
                for n in r {
                    if let wasmparser::Name::Function(map) = n.expect("names") {
                        for x in map {
                            let x = x.expect("name");
                            if let Some(k) = x.index.checked_sub(imports) {
                                names.push((k, x.name.to_owned()));
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let name = |k: u32| {
        names
            .iter()
            .find(|(i, _)| *i == k)
            .map_or("?", |(_, n)| n.as_str())
            .to_owned()
    };
    let root = names.iter().find(|(_, n)| n == "main").expect("main").0;
    // Depth-first from `main`, a function on the path again being a cycle.
    let mut reached = Vec::new();
    let mut stack = vec![(root, vec![root])];
    while let Some((k, path)) = stack.pop() {
        reached.push(name(k));
        for &c in &calls[k as usize] {
            assert!(
                !path.contains(&c),
                "a cycle of direct calls through {}",
                name(c)
            );
            stack.push((c, [path.clone(), vec![c]].concat()));
        }
    }
    for cold in ["rt:list_copy", "rt:list_grow", "rt:panic_with", "rt:alloc"] {
        assert!(
            !reached.iter().any(|n| n.starts_with(cold)),
            "{cold} is a direct call from main: {reached:?}"
        );
    }
    assert!(reached.iter().any(|n| n.starts_with("rt:list_unique")));
}

/// A static record keeps one copy per content, apart from plain bytes of
/// the same content, and a session extension relocates its address word
/// once, so it addresses the extension's own text (`ref.static.literal`).
#[test]
fn session_static_record_relocates_its_address_word_once() {
    // ruled out: a failed link or a missing section fails this test.
    let base = Module::default();
    let (_, manifest) = base.finish_session(true).expect("base");
    let mut extension = Module::default();
    let text = extension.static_bytes(b"REC!", 1);
    let mut bytes = 0u32.to_le_bytes().to_vec();
    bytes.extend_from_slice(&4u32.to_le_bytes());
    let record = extension.static_record(&bytes, 4, &[(0, text)]);
    assert_eq!(extension.static_record(&bytes, 4, &[(0, text)]), record);
    assert_ne!(extension.static_bytes(&bytes, 4), record);
    let record_at = extension.static_address(record);
    let mut f = extension.func("record", vec![], vec![Val::I32]);
    f.mark_static(text);
    f.static_addr(record);
    let key = Sym::Inst(Hash128(652));
    extension.define(key.clone(), f);
    extension.export("record", key);
    // ruled out: the extension links against the base just made.
    let (extension, _) = extension.finish_extension(&manifest).expect("extension");
    validate(&extension.wasm);
    // ruled out: every session extension has well-formed payloads and
    // its `hd.session` metadata.
    let metadata = wasmparser::Parser::new(0)
        .parse_all(&extension.wasm)
        // ruled out: a validated module's payloads parse.
        .find_map(|p| match p.expect("payload") {
            wasmparser::Payload::CustomSection(c) if c.name() == "hd.session" => {
                Some(c.data().to_vec())
            }
            _ => None,
        })
        // ruled out: a session extension always writes `hd.session`.
        .expect("session metadata");
    // ruled out: the metadata is whole words.
    let word = |k: usize| u32::from_le_bytes(metadata[k * 4..k * 4 + 4].try_into().expect("word"));
    assert_eq!(word(4), 1, "one relocation for the deduplicated record");
    assert_eq!(word(5), record_at - hd_wasm::testing::module::STATIC_BASE);
}

/// A session extension lays out only the static data its own functions
/// and new bindings reach (#2841): the data of a function an earlier
/// module defined stays in that module, so each input's segment holds its
/// own literals whatever the size of what it calls.
#[test]
fn session_extension_lays_out_only_the_data_it_reaches() {
    let data_bytes = |earlier: usize| {
        let old = Sym::Inst(Hash128(690));
        let body = |m: &mut Module| {
            let table = m.static_bytes(&vec![7u8; earlier], 1);
            let mut f = m.func("old", vec![], vec![Val::I32]);
            f.static_addr(table);
            f
        };
        let mut base = Module::default();
        let f = body(&mut base);
        base.define(old.clone(), f);
        base.export("old", old.clone());
        // ruled out: a failed link fails this test.
        let (_, manifest) = base.finish_session(true).expect("base");
        // The extension lowers the earlier function again, as a REPL
        // input's build does, and calls it with a literal of its own.
        let mut extension = Module::default();
        let f = body(&mut extension);
        extension.define(old.clone(), f);
        let own = extension.static_bytes(b"own literal", 1);
        let mut f = extension.func("fresh", vec![], vec![Val::I32; 2]);
        f.call(old);
        f.static_addr(own);
        let key = Sym::Inst(Hash128(691));
        extension.define(key.clone(), f);
        extension.export("fresh", key);
        // ruled out: the extension links against the base just made.
        let (extension, _) = extension.finish_extension(&manifest).expect("extension");
        validate(&extension.wasm);
        wasmparser::Parser::new(0)
            .parse_all(&extension.wasm)
            .filter_map(|p| match p.expect("payload") {
                wasmparser::Payload::DataSection(r) => Some(r),
                _ => None,
            })
            .flatten()
            // ruled out: a validated module's data segments parse.
            .map(|d| d.expect("segment").data.len())
            .sum::<usize>()
    };
    let (small, large) = (data_bytes(64), data_bytes(64 * 1024));
    assert_eq!(
        small, large,
        "the earlier function's data is not laid out again"
    );
    assert!(
        small < 64,
        "{small} bytes: only the extension's own literal"
    );
}

/// A data relocation must never reinterpret an integer whose value happens
/// to equal an address: a session extension adds its segment's base to a
/// static address only (`Ins::Static`), when it is encoded.
#[test]
fn session_static_relocation_preserves_integer_constants() {
    use hd_wasm::testing::module::STATIC_BASE;
    // ruled out: a failed link fails this test.
    let base = Module::default();
    let (_, manifest) = base.finish_session(true).expect("base");
    let mut extension = Module::default();
    let text = extension.static_bytes(b"session text", 1);
    let at = extension.static_address(text);
    let mut f = extension.func("extension", vec![], vec![Val::I32; 2]);
    f.u32(at);
    f.static_addr(text);
    let key = Sym::Inst(Hash128(646));
    extension.define(key.clone(), f);
    extension.export("extension", key);
    // ruled out: the extension links against the base just made.
    let (extension, _) = extension.finish_extension(&manifest).expect("extension");
    validate(&extension.wasm);
    let constant = |value: u32| {
        format!(
            "{:?}",
            wasmparser::Operator::I32Const {
                value: value.cast_signed()
            }
        )
    };
    let found = wasmparser::Parser::new(0)
        .parse_all(&extension.wasm)
        .any(|p| {
            // ruled out: a validated module's payloads and bodies parse.
            let wasmparser::Payload::CodeSectionEntry(body) = p.expect("payload") else {
                return false;
            };
            let ops: Vec<String> = (body.get_operators_reader().expect("operators").into_iter())
                .map(|op| format!("{:?}", op.expect("operator")))
                .collect();
            ops.windows(4).any(|w| {
                w[0] == constant(at)
                    && w[1].starts_with("GlobalGet")
                    && w[2] == constant(at - STATIC_BASE)
                    && w[3] == "I32Add"
            })
        });
    assert!(
        found,
        "the integer stays, and the address adds the session base"
    );
}

/// Ordinary modules lower the explicit operand before optimizations, so the
/// resulting bytes remain exactly those of the original constant emission.
#[test]
fn session_static_operands_keep_ordinary_wasm_identical() {
    fn emit(symbolic: bool) -> Vec<u8> {
        let mut m = Module::default();
        let address = m.static_bytes(b"a static literal", 1);
        let mut f = m.func("literal", vec![], vec![Val::I32]);
        if symbolic {
            f.static_addr(address);
        } else {
            f.mark_static(address);
            f.u32(m.static_address(address));
        }
        let key = Sym::Inst(Hash128(646));
        m.define(key.clone(), f);
        m.export("literal", key);
        m.finish().expect("link")
    }
    let ordinary = emit(false);
    validate(&ordinary);
    assert_eq!(emit(true), ordinary);
}

/// Even a scalar first input must provide the shared shadow stack and a
/// growable table: a later input may introduce a wide call or new glue.
#[test]
fn session_base_exports_shared_storage_and_keeps_its_table_growable() {
    use hd_wasm::testing::module::Global;
    let mut m = Module::default();
    let key = Sym::Inst(Hash128(646));
    let global = Global::Storage(Hash128(17), 0, Val::I32);
    let mut f = m.func("counter", vec![], vec![Val::I32]);
    f.i32(1);
    f.global_set(global);
    f.global_get(global);
    m.define(key.clone(), f);
    m.export("counter", key);
    let (mapped, _) = m.finish_session(true).expect("session base");
    validate(&mapped.wasm);
    let mut memories = 0;
    let mut globals = 0;
    let mut exported_globals = 0;
    let mut exports = Vec::new();
    for payload in wasmparser::Parser::new(0).parse_all(&mapped.wasm) {
        match payload.expect("payload") {
            wasmparser::Payload::MemorySection(r) => memories = r.count(),
            wasmparser::Payload::GlobalSection(r) => globals = r.count(),
            wasmparser::Payload::TableSection(r) => {
                let table = r.into_iter().next().expect("shared table").expect("table");
                assert_eq!(table.ty.initial, 0);
                assert_eq!(table.ty.maximum, None);
            }
            wasmparser::Payload::ExportSection(r) => {
                for e in r {
                    let e = e.expect("export");
                    exported_globals += u32::from(e.kind == wasmparser::ExternalKind::Global);
                    exports.push(e.name.to_owned());
                }
            }
            _ => {}
        }
    }
    assert_eq!(memories, 2);
    assert_eq!(globals, 3); // counter, shared stack pointer and lower boundary
    assert_eq!(exported_globals, globals);
    for name in [
        "hd.x",
        "hd.session.heap",
        "hd.session.table",
        "hd.session.f.0",
    ] {
        assert!(exports.iter().any(|e| e == name), "missing {name}");
    }
}

/// A base cannot specialize away capabilities just because input 1 never
/// uses them: later modules must see the same cancellation runtime.
#[test]
fn session_base_does_not_assume_future_cancellation_is_absent() {
    let mut m = Module::default();
    let key = Sym::Inst(Hash128(646));
    let mut f = m.func("future_features", vec![], vec![Val::I32]);
    f.helper(Helper::CanCancel);
    m.define(key.clone(), f);
    m.export("future_features", key);
    let (mapped, _) = m.finish_session(true).expect("session base");
    validate(&mapped.wasm);
    let mut constants = Vec::new();
    for payload in wasmparser::Parser::new(0).parse_all(&mapped.wasm) {
        if let wasmparser::Payload::CodeSectionEntry(body) = payload.expect("payload") {
            for op in body.get_operators_reader().expect("operators") {
                if let wasmparser::Operator::I32Const { value } = op.expect("operator") {
                    constants.push(value);
                }
            }
        }
    }
    assert_eq!(constants, [1]);
}

/// Literal shared-data values cross the old value's release through a
/// temporary. Collected init roots need no entry helper to expose them;
/// an open session must still read storage that future inputs can change.
#[test]
fn collected_init_constants_cross_temporaries_only_in_closed_programs()
-> Result<(), Box<dyn std::error::Error>> {
    for session in [false, true] {
        let mut m = Module::default();
        m.facts_mut().optimized = true;
        let init = Hash128(1388);
        let field = hd_wasm::testing::module::Global::Storage(Hash128(1389), 0, Val::I32);
        let length = hd_wasm::testing::module::Global::Storage(Hash128(1389), 1, Val::I32);
        m.facts_mut().init_insts.push(init);
        let mut f = m.func("init", vec![], vec![]);
        let value = f.local(Val::I32);
        f.i32(42);
        f.set(value);
        f.global_get(field);
        f.helper(Helper::ReleaseRef);
        f.get(value);
        f.i32(9);
        f.global_set(length);
        f.global_set(field);
        m.define(Sym::Inst(init), f);
        m.export("init", Sym::Inst(init));
        let mut f = m.func("read", vec![], vec![Val::I32]);
        f.global_get(field);
        m.define(Sym::Inst(Hash128(1390)), f);
        m.export("read", Sym::Inst(Hash128(1390)));
        let wasm = if session {
            m.finish_session(true)?.0.wasm
        } else {
            m.finish()?
        };
        validate(&wasm);
        let mut sets = 0;
        let mut function = 0;
        let mut init_index = None;
        for payload in wasmparser::Parser::new(0).parse_all(&wasm) {
            match payload? {
                wasmparser::Payload::ImportSection(imports) => {
                    for import in imports.into_imports() {
                        function += u32::from(matches!(import?.ty, wasmparser::TypeRef::Func(_)));
                    }
                }
                wasmparser::Payload::ExportSection(exports) => {
                    for export in exports {
                        let export = export?;
                        if export.name == "init" {
                            init_index = Some(export.index);
                        }
                    }
                }
                wasmparser::Payload::CodeSectionEntry(body) => {
                    // Runtime helpers may write their own globals. This test
                    // measures the collected initializer's storage writes.
                    if Some(function) == init_index {
                        for op in body.get_operators_reader()? {
                            sets +=
                                usize::from(matches!(op?, wasmparser::Operator::GlobalSet { .. }));
                        }
                    }
                    function += 1;
                }
                _ => {}
            }
        }
        assert!(init_index.is_some());
        assert_eq!(sets, 2 * usize::from(session));
    }
    Ok(())
}

/// Runs a real base and extension on Node. The extension calls the old
/// function through its old table slot, shares its mutable global, relocates
/// fresh static data through an allocation, and appends a new table entry.
#[test]
fn session_extension_shares_state_and_appends_without_reinitializing() {
    use hd_wasm::testing::module::{Address, Global, HEAP, Ins, STATIC_BASE, mem};
    use hd_wasm::testing::op::Op as I;

    fn bump(m: &Module) -> hd_wasm::testing::module::Func {
        let mut f = m.func("bump", vec![], vec![Val::I32]);
        let counter = Address::Binding(Hash128(646));
        let value = f.local(Val::I32);
        f.address(counter);
        f.op(I::I32Load(mem(HEAP, 0, 2)));
        f.i32(1);
        f.op(I::I32Add);
        f.set(value);
        f.address(counter);
        f.get(value);
        f.op(I::I32Store(mem(HEAP, 0, 2)));
        f.get(value);
        f
    }
    let old = Sym::Inst(Hash128(646));
    let fresh = Sym::Inst(Hash128(647));
    let tail = Sym::Inst(Hash128(648));
    let mut base = Module::default();
    // Data of one alignment is placed in request order.
    base.static_bytes(b"BASE", 4);
    let counter_slot = base.static_slot(4, 4);
    base.facts_mut()
        .binding_slots
        .insert(Hash128(646), counter_slot);
    base.define(old.clone(), bump(&base));
    base.export("bump", old.clone());
    base.export("alloc", Sym::Helper(Helper::Alloc));
    let mut address = base.func("old_slot", vec![], vec![Val::I32]);
    address.table_slot(old.clone());
    let address_key = Sym::Inst(Hash128(649));
    base.define(address_key.clone(), address);
    base.export("old_slot", address_key);
    let (base, manifest) = base.finish_session(true).expect("base");
    validate(&base.wasm);

    let mut extension = Module::default();
    extension.define(old.clone(), bump(&extension));
    let literal = extension.static_bytes(b"TAIL", 4);
    let new_binding = Hash128(651);
    let new_binding_slot = extension.static_slot(4, 4);
    extension
        .facts_mut()
        .binding_slots
        .insert(new_binding, new_binding_slot);
    let mut f = extension.func("fresh", vec![], vec![Val::I32]);
    let fresh_counter = Global::Storage(Hash128(647), 0, Val::I32);
    f.global_get(fresh_counter);
    f.i32(17);
    f.op(I::I32Add);
    f.global_set(fresh_counter);
    f.global_get(fresh_counter);
    extension.define(fresh.clone(), f);
    let parent = extension.vtable(vec![old.clone()]);
    let child = extension.vtable_with(vec![fresh.clone()], vec![parent]);
    let mut f = extension.func("tail", vec![], vec![Val::I32; 7]);
    f.table_slot(old);
    f.call_indirect(vec![], vec![Val::I32]);
    f.static_addr(literal);
    f.op(I::I32Load8U(mem(HEAP, 0, 0)));
    f.u32(STATIC_BASE); // Same number as `literal`, deliberately not relocated.
    f.table_slot(fresh.clone());
    f.push(Ins::VTable(child));
    f.address(Address::Binding(Hash128(646)));
    f.address(Address::Binding(new_binding));
    extension.define(tail.clone(), f);
    extension.export("tail", tail);
    let (extension, manifest) = extension.finish_extension(&manifest).expect("extension");
    validate(&extension.wasm);
    // No old function body is redefined in the extension.
    let definitions: u32 = wasmparser::Parser::new(0)
        .parse_all(&extension.wasm)
        .filter_map(|p| match p.expect("payload") {
            wasmparser::Payload::FunctionSection(r) => Some(r.count()),
            _ => None,
        })
        .sum();
    assert_eq!(definitions, 2);
    let mut third = Module::default();
    let mut f = third.func("third", vec![], vec![Val::I32; 3]);
    f.call(Sym::Inst(Hash128(646)));
    f.global_get(fresh_counter);
    f.call(fresh);
    let third_key = Sym::Inst(Hash128(650));
    third.define(third_key.clone(), f);
    third.export("third", third_key);
    let (third, _) = third.finish_extension(&manifest).expect("third module");
    validate(&third.wasm);
    let script = format!(
        r"
const baseModule = new WebAssembly.Module(new Uint8Array({base:?}));
const imports = {{}};
for (const i of WebAssembly.Module.imports(baseModule)) {{
    (imports[i.module] ??= {{}})[i.name] = () => {{ throw Error('unexpected host call'); }};
}}
const base = new WebAssembly.Instance(baseModule, imports).exports;
if (base.bump() !== 1 || base.old_slot() !== 0) throw Error('bad base');
const module = new WebAssembly.Module(new Uint8Array({tail:?}));
const metadata = new DataView(WebAssembly.Module.customSections(module, 'hd.session')[0]);
// Static storage comes from the base's private bump allocator.
const block = base.alloc(metadata.getUint32(8, true) + 8);
new Uint8Array(base['hd.session.heap'].buffer, block, 8).fill(0);
const data = block + 8;
const table = base['hd.session.table'];
const prefixLength = table.length;
table.grow(metadata.getUint32(12, true) - table.length);
const extension = new WebAssembly.Instance(module, {{
    'hd:session:0': base,
    'hd:session': {{ data: new WebAssembly.Global({{value:'i32', mutable:false}}, data) }},
}}).exports;
const heapView = new DataView(base['hd.session.heap'].buffer);
for (let i = 0; i < metadata.getUint32(16, true); i++) {{
    const at = data + metadata.getUint32(20 + i * 4, true);
    heapView.setUint32(at, heapView.getUint32(at, true) + data - 16, true);
}}
const values = extension.tail();
if (JSON.stringify(values.slice(0,3)) !== '[2,84,16]' || values[3] !== prefixLength) throw Error('bad tail: ' + values);
if (heapView.getUint32(values[4], true) !== values[3]) throw Error('child table slot');
const parent = heapView.getUint32(values[4] + 4, true);
if (parent < data || parent >= data + metadata.getUint32(8, true)) throw Error('parent pointer was not relocated');
if (heapView.getUint32(parent, true) !== 0) throw Error('old parent table slot moved');
if (heapView.getUint32(values[5], true) !== 2) throw Error('binding address does not see old calls');
heapView.setUint32(values[5], 100, true);
if (base.bump() !== 101) throw Error('old code does not see the new alias');
if (values[6] !== data + 4 || heapView.getUint32(values[6], true) !== 0) throw Error('new binding initializer was not relocated');
if (table.get(values[3])() !== 17) throw Error('new table slot');
const heap = new Uint8Array(base['hd.session.heap'].buffer);
if (String.fromCharCode(...heap.slice(16,20)) !== 'BASE') throw Error('base data overwritten');
if (String.fromCharCode(...heap.slice(data,data+4)) !== 'TAIL') throw Error('missing extension data');
const thirdModule = new WebAssembly.Module(new Uint8Array({third:?}));
const thirdMetadata = new DataView(WebAssembly.Module.customSections(thirdModule, 'hd.session')[0]);
const thirdData = base.alloc(thirdMetadata.getUint32(8, true) + 8) + 8;
table.grow(thirdMetadata.getUint32(12, true) - table.length);
const third = new WebAssembly.Instance(thirdModule, {{
    'hd:session:0': base, 'hd:session:1': extension,
    'hd:session': {{data: new WebAssembly.Global({{value:'i32', mutable:false}}, thirdData)}},
}}).exports;
if (JSON.stringify(third.third()) !== '[102,17,34]') throw Error('third module lost an earlier global or function');
console.log('session extension passed');
",
        base = base.wasm,
        tail = extension.wasm,
        third = third.wasm
    );
    let output = hd_testkit::node::command()
        .args(["--input-type=module", "-e", &script])
        .output()
        .expect("Node available");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "session extension passed"
    );
}

/// Earlier wide functions must be imported after both modules agree on the
/// lowered ABI, and both callers must use the same shadow stack pointer.
#[test]
fn session_extension_reuses_a_lowered_wide_function() {
    use hd_wasm::testing::op::Op as I;
    fn define_wide(m: &mut Module, key: Sym, width: usize) {
        let mut f = m.func("wide", vec![Val::I32; width], vec![Val::I32]);
        f.get(0);
        f.get(u32::try_from(width - 1).expect("width"));
        f.op(I::I32Add);
        m.define(key, f);
    }
    fn caller(m: &mut Module, wide: Sym, width: usize, offset: u32, key: u128) {
        let mut f = m.func("call", vec![], vec![Val::I32]);
        for i in 0..u32::try_from(width).expect("width") {
            f.u32(i + offset);
        }
        f.call(wide);
        let key = Sym::Inst(Hash128(key));
        m.define(key.clone(), f);
        m.export("call", key);
    }
    let width = hd_wasm::testing::wide::WIDTH + 3;
    let wide = Sym::Inst(Hash128(670));
    let mut base = Module::default();
    define_wide(&mut base, wide.clone(), width);
    caller(&mut base, wide.clone(), width, 0, 671);
    let (base, manifest) = base.finish_session(true).expect("base");
    validate(&base.wasm);
    let mut extension = Module::default();
    define_wide(&mut extension, wide.clone(), width);
    caller(&mut extension, wide, width, 100, 672);
    let (extension, _) = extension.finish_extension(&manifest).expect("extension");
    validate(&extension.wasm);
    let script = format!(
        r"
const runtime = {{panic() {{ throw Error('unexpected frame overflow'); }}, stderr() {{}}}};
const base = new WebAssembly.Instance(new WebAssembly.Module(new Uint8Array({base:?})), {{'hd:rt': runtime}}).exports;
const extension = new WebAssembly.Instance(new WebAssembly.Module(new Uint8Array({extension:?})), {{
    'hd:rt': runtime,
    'hd:session:0': base,
    'hd:session': {{data: new WebAssembly.Global({{value:'i32', mutable:false}}, 0)}},
}}).exports;
if (base.call() !== 66 || extension.call() !== 266 || base.call() !== 66) throw Error('wide ABI or shared shadow stack');
",
        base = base.wasm,
        extension = extension.wasm
    );
    run_session_node(&script);
}

fn run_session_node(script: &str) {
    use std::io::Write;
    use std::process::Stdio;
    let mut child = hd_testkit::node::command()
        .args(["--input-type=module"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("Node available");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(script.as_bytes())
        .expect("script");
    let output = child.wait_with_output().expect("Node result");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Import discovery must include aliases and vtable-only targets, which
/// have no call instruction in any newly defined body.
#[test]
fn session_extension_imports_export_only_and_vtable_only_functions() {
    use hd_wasm::testing::module::Ins;
    let first = Sym::Inst(Hash128(680));
    let second = Sym::Inst(Hash128(681));
    let mut base = Module::default();
    for (key, value) in [(first.clone(), 42), (second.clone(), 43)] {
        let mut f = base.func("value", vec![], vec![Val::I32]);
        f.i32(value);
        base.define(key, f);
    }
    base.export("value", first.clone());
    base.retain_instances(&[Hash128(681)]);
    let (base, manifest) = base.finish_session(true).expect("base");
    let mut extension = Module::default();
    extension.export("alias", first);
    let table = extension.vtable(vec![second]);
    let mut f = extension.func("vtable", vec![], vec![Val::I32]);
    f.push(Ins::VTable(table));
    let key = Sym::Inst(Hash128(682));
    extension.define(key.clone(), f);
    extension.export("vtable", key);
    let (extension, _) = extension.finish_extension(&manifest).expect("extension");
    validate(&extension.wasm);
    let script = format!(
        r"
const runtime = {{panic() {{ throw Error('unexpected frame overflow'); }}, stderr() {{}}}};
const base = new WebAssembly.Instance(new WebAssembly.Module(new Uint8Array({base:?})), {{'hd:rt': runtime}}).exports;
base['hd.session.table'].grow(1);
const extension = new WebAssembly.Instance(new WebAssembly.Module(new Uint8Array({extension:?})), {{
    'hd:rt': runtime,
    'hd:session:0': base,
    'hd:session': {{data: new WebAssembly.Global({{value:'i32', mutable:false}}, 4096)}},
}}).exports;
if (extension.alias() !== 42) throw Error('export-only function');
const slot = new DataView(base['hd.session.heap'].buffer).getUint32(extension.vtable(), true);
if (base['hd.session.table'].get(slot)() !== 43) throw Error('vtable-only function');
",
        base = base.wasm,
        extension = extension.wasm
    );
    run_session_node(&script);
}

/// The real JS session restores initialized storage after reinstantiating
/// data segments, and replays only the tail without repeating host calls.
#[test]
fn session_host_restores_checkpoint_and_active_tail_without_effects() {
    use hd_wasm::testing::module::{Address, Global, HEAP, Import, mem};
    use hd_wasm::testing::op::Op as I;

    let counter = Global::Storage(Hash128(690), 0, Val::I32);
    let place = Hash128(691);
    let mut previous = None;
    let mut base_manifest = None;
    let mut modules = Vec::new();
    for number in 1_u32..=4 {
        let mut m = Module::default();
        if number == 1 {
            let slot = m.static_slot(4, 4);
            m.facts_mut().binding_slots.insert(place, slot);
            m.export("hd.session.alloc", Sym::Helper(Helper::Alloc));
        }
        m.static_bytes(&[u8::try_from(number).unwrap(); 16], 1);
        let mut init = m.func("init", vec![], vec![]);
        init.call(Sym::Import(Import::new(
            "hd:Random",
            "next_u64",
            &[],
            &[Val::I64],
        )));
        init.op(I::Drop);
        init.global_get(counter);
        init.i32(1);
        init.op(I::I32Add);
        init.global_set(counter);
        init.address(Address::Binding(place));
        init.global_get(counter);
        init.op(I::I32Store(mem(HEAP, 0, 2)));
        let key = Sym::Inst(Hash128(700 + u128::from(number)));
        m.define(key.clone(), init);
        if number == 2 {
            m.export("hd.init.21", key.clone());
        }
        m.export(format!("hd.init.{number}"), key);
        let mut poll = m.func("poll", vec![Val::I32], vec![Val::I32]);
        for memory in [false, true] {
            if memory {
                poll.address(Address::Binding(place));
                poll.op(I::I32Load(mem(HEAP, 0, 2)));
            } else {
                poll.global_get(counter);
            }
            poll.u32(number);
            poll.op(I::I32Ne);
            poll.op(I::If(wasm_encoder::BlockType::Empty));
            poll.op(I::Unreachable);
            poll.op(I::End);
        }
        poll.i32(0);
        let key = Sym::Inst(Hash128(710 + u128::from(number)));
        m.define(key.clone(), poll);
        if number == 2 {
            m.export("hd.poll.21", key.clone());
        }
        m.export(format!("hd.poll.{number}"), key);
        let (mapped, added) = match &previous {
            None => m.finish_session(true),
            Some(previous) => m.finish_extension(previous),
        }
        .expect("linked module");
        validate(&mapped.wasm);
        modules.push(mapped.wasm);
        if number == 1 {
            base_manifest = Some(added.clone());
        }
        previous = Some(added);
    }
    let mut cancelled = Module::default();
    let mut init = cancelled.func("waiting_init", vec![], vec![]);
    init.i32(100);
    init.global_set(counter);
    init.address(Address::Binding(place));
    init.i32(100);
    init.op(I::I32Store(mem(HEAP, 0, 2)));
    init.op(I::I64Const(30_000_000_000));
    init.call(Sym::Import(Import::new(
        "hd:Clock",
        "sleep.start",
        &[Val::I64],
        &[Val::I32, Val::I32],
    )));
    init.op(I::Drop);
    init.op(I::Drop);
    let key = Sym::Inst(Hash128(720));
    cancelled.define(key.clone(), init);
    cancelled.export("hd.init.20", key);
    let mut poll = cancelled.func("waiting_poll", vec![Val::I32], vec![Val::I32]);
    poll.i32(-1);
    let key = Sym::Inst(Hash128(721));
    cancelled.define(key.clone(), poll);
    cancelled.export("hd.poll.20", key);
    let mut cleanup = cancelled.func("cancel_cleanup", vec![], vec![]);
    cleanup.i32(200);
    cleanup.global_set(counter);
    let key = Sym::Inst(Hash128(722));
    cancelled.define(key.clone(), cleanup);
    cancelled.export("hd.cancel", key);
    let (cancelled, _) = cancelled
        .finish_extension(base_manifest.as_ref().unwrap())
        .expect("cancelled extension");
    validate(&cancelled.wasm);
    let host = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../host/core.ts")
        .canonicalize()
        .unwrap();
    let script = format!(
        r"
import assert from 'node:assert/strict';
import {{pathToFileURL}} from 'node:url';
const {{createSession}} = await import(new URL('session.ts', pathToFileURL({host:?})));
const modules = {modules:?}.map(bytes => new Uint8Array(bytes));
const cancelled = new Uint8Array({cancelled:?});
for (const cap of [1, 300, 100000]) {{
    const errors = [];
    const session = createSession({{out: t => errors.push(t), err: t => errors.push(t)}}, {{}}, null, {{journalCap: cap}});
    const sources = [];
    try {{
        for (const [epoch, wasm] of modules.entries()) {{
            sources.push([epoch + 1, `input ${{epoch + 1}}`]);
            const ran = await session.run(wasm, sources, epoch + 1);
            assert.equal(ran.live.status, 0);
            const calls = session.hostCalls();
            const journal = session.journal();
            const restored = await session.run(wasm, sources, null);
            assert.deepEqual(restored.kept, sources.map(([n]) => n));
            assert.equal(restored.live, null);
            assert.equal(session.hostCalls(), calls);
            assert.deepEqual(session.journal(), journal);
            assert.deepEqual(await session.run(wasm, sources, null, journal), restored);
            await assert.rejects(session.run(wasm, sources, null, new Uint8Array()), /current journal/);
            assert.deepEqual(errors, []);
        }}
        assert.equal(session.hostCalls(), 4);
        assert.equal(session.checkpointStats().epochs, 4);
        // The intermediate cap tests replay across an ABI-sized journal cut.
        // Only the extreme caps prescribe whether a cut must have happened.
        if (cap === 1) assert.ok(session.checkpointStats().archivedJournals > 0);
        if (cap === 100000) assert.equal(session.checkpointStats().archivedJournals, 0);
        await assert.rejects(session.run(modules[0], sources, null), /changed session code/);
    }} finally {{ session.close(); }}
}}
for (const cap of [1, 100000]) {{
    const errors = [];
    const session = createSession({{out: () => {{}}, err: t => errors.push(t)}}, {{}}, null, {{journalCap: cap}});
    try {{
        assert.equal((await session.run(modules[0], [[1, 'base']], 1)).live.status, 0);
        const waiting = session.run(cancelled, [[1, 'base'], [20, 'cancelled']], 20);
        const timer = setTimeout(() => session.stop(), 5);
        const ended = await waiting;
        clearTimeout(timer);
        assert.equal(ended.live.end.kind, 'cancelled');
        const next = await session.run(modules[1], [[1, 'base'], [21, 'next']], 21);
        assert.deepEqual(next.skipped, [20]);
        assert.equal(next.live.status, 0);
        assert.equal(session.hostCalls(), 3, 'the cancelled host call is never retried');
        assert.deepEqual(errors, ['cancelled\n']);
    }} finally {{ session.close(); }}
}}
const foreign = createSession({{out: () => {{}}, err: () => {{}}}});
try {{
    await assert.rejects(foreign.run(modules[3], [], null), /original provider session/);
}} finally {{ foreign.close(); }}
",
        host = host.to_string_lossy(),
        cancelled = cancelled.wasm,
    );
    run_session_node(&script);
}

/// Fixed byte extraction agrees with an arithmetic modulo oracle, including
/// discarded high words and the signed boundary of each target word.
#[test]
fn constant_words_keep_their_modular_integer_value() {
    use hd_wasm::testing::emit::{integer_const, low_u32};
    use hd_wasm::testing::op::Op as I;

    for high in [0, 1, 0x7fff_ffff, 0x8000_0000, u64::from(u32::MAX)] {
        for low in [0, 1, 0x7fff_ffff, 0x8000_0000, u64::from(u32::MAX)] {
            let bits = (high << 32) | low;
            assert_eq!(u64::from(low_u32(bits)), bits % (1u64 << 32));
        }
    }
    let mut values = vec![i128::MIN, i128::MIN + 1, i128::MAX - 1, i128::MAX];
    for boundary in [
        0,
        1i128 << 7,
        1i128 << 8,
        1i128 << 15,
        1i128 << 16,
        1i128 << 31,
        1i128 << 32,
        1i128 << 63,
        1i128 << 64,
    ] {
        for offset in -1..=1 {
            values.push(boundary + offset);
            values.push(-boundary + offset);
        }
    }
    for value in values {
        for width in [32, 64] {
            let modulus = 1i128 << width;
            let sign = modulus / 2;
            let expected = (value.rem_euclid(modulus) + sign) % modulus - sign;
            let actual = match integer_const(value, width == 64) {
                I::I32Const(n) if width == 32 => i128::from(n),
                I::I64Const(n) if width == 64 => i128::from(n),
                other => panic!("wrong constant width: {other:?}"),
            };
            assert_eq!(actual, expected, "value={value}, width={width}");
        }
    }
}

/// A checked operation with a constant operand overflows exactly when the
/// other operand leaves `operand_range`: every 8-bit operand pair of `+`,
/// both orders of `-`, `*` and unary `-`, signed and unsigned.
#[test]
fn a_constant_operand_range_matches_the_exact_result() {
    use hd_tir::ir::PrimOp;
    use hd_wasm::testing::emit::{int_range, operand_range};
    for signed in [true, false] {
        let (min, max) = int_range(8, signed);
        for c in min..=max {
            for (op, c_left) in [
                (PrimOp::Add, false),
                (PrimOp::Sub, false),
                (PrimOp::Sub, true),
                (PrimOp::Mul, false),
            ] {
                let (lo, hi) = operand_range(op, c, c_left, (min, max));
                for x in min..=max {
                    let exact = match (op, c_left) {
                        (PrimOp::Add, _) => x + c,
                        (PrimOp::Sub, false) => x - c,
                        (PrimOp::Sub, true) => c - x,
                        _ => x * c,
                    };
                    let fits = (min..=max).contains(&exact);
                    assert_eq!((lo..=hi).contains(&x), fits, "{op:?} {c} {c_left} {x}");
                }
            }
        }
        let (lo, hi) = operand_range(PrimOp::Neg, 0, true, (min, max));
        for x in min..=max {
            assert_eq!((lo..=hi).contains(&x), (min..=max).contains(&-x));
        }
    }
}

/// Declarations queried before reach must match the independently built
/// helper ABI, including structured boundaries and dispatch adapters.
#[test]
fn ungenerated_helper_shapes_match_their_constructed_functions() {
    use hd_wasm::testing::rt::{HostCounts, RefLayout, RefRead};
    use hd_wasm::testing::task::{HostArg, HostRes};
    let check = |helper: Helper| {
        let actual = hd_wasm::testing::rt::helper(&helper, &mut Module::default());
        assert_eq!(
            hd_wasm::testing::rt::arity(&helper),
            (actual.params.len(), actual.results.len()),
            "{}",
            actual.name
        );
    };
    let entry = hd_wasm::testing::map::Entry {
        size: 8,
        leaves: vec![word(0), word(4)],
        keys: 1,
        key_counted: hd_wasm::testing::rt::Counted::None,
        val_counted: hd_wasm::testing::rt::Counted::None,
        cyclic: false,
    };
    let ops = hd_wasm::testing::map::KeyOps::I32(Hash128(7));
    let tuple = hd_wasm::testing::layout::Mem {
        size: 12,
        align: 4,
        leaves: vec![word(0), word(4), word(8)],
        niche: None,
        uninhabited: false,
    };
    for helper in [
        Helper::MapHash {
            key: vec![Val::I32],
            ops: ops.clone(),
        },
        Helper::MapFind {
            entry: entry.clone(),
            ops: ops.clone(),
        },
        Helper::MapLookup {
            entry: entry.clone(),
            ops: ops.clone(),
            probe: false,
        },
        Helper::MapLookup {
            entry: entry.clone(),
            ops: ops.clone(),
            probe: true,
        },
        Helper::MapPut {
            entry: entry.clone(),
        },
        Helper::MapSlotNext,
        Helper::BytesIndexPair,
        Helper::MapStep {
            entry,
            // ruled out: past the value-size limit; a few scalars fit.
            item: Box::new(
                hd_wasm::testing::layout::flat_of(&[vec![], vec![tuple]]).expect("fits"),
            ),
        },
        Helper::DynSlot {
            target: Hash128(8),
            body: false,
            retained_result: hd_wasm::testing::rt::Counted::Address {
                index: 0,
                known: true,
            },
            leaves: None,
            table: None,
            params: vec![Val::I64, Val::F64],
            results: vec![Val::I32],
            receiver: hd_wasm::testing::rt::Counted::None,
            own: vec![
                (1, hd_wasm::testing::rt::Counted::None),
                (1, hd_wasm::testing::rt::Counted::None),
            ],
            given: vec![],
            ctx: None,
        },
        Helper::DynRead {
            target: Hash128(8),
            retained_result: hd_wasm::testing::rt::Counted::Address {
                index: 0,
                known: true,
            },
            read: RefRead {
                value: RefLayout {
                    size: 4,
                    leaves: vec![word(0)],
                    counted: hd_wasm::testing::rt::Counted::None,
                },
            },
            params: vec![Val::I64],
            results: vec![Val::I32],
            receiver: hd_wasm::testing::rt::Counted::None,
            own: vec![(1, hd_wasm::testing::rt::Counted::None)],
            given: vec![],
            ctx: None,
        },
    ] {
        check(helper);
    }
    for results in [vec![], vec![Val::I64, Val::F64]] {
        check(Helper::PendingPoll {
            results: results.clone(),
        });
        for part in 0..=2 {
            check(Helper::Race {
                part,
                results: results.clone(),
                counted: hd_wasm::testing::rt::Counted::None,
            });
        }
    }
    let all_element = Elem {
        size: 4,
        leaves: vec![word(0)],
        counted: hd_wasm::testing::rt::Counted::None,
        parts: vec![],
        cyclic: false,
        leaf: false,
    };
    for part in 0..=5 {
        check(Helper::All {
            part,
            elem: all_element.clone(),
        });
    }
    check(Helper::Enc(every_boundary_type()));
    check(Helper::Dec(every_boundary_type()));
    // A C call returning a handle gives its trait value's two values; a
    // point's cancel of its child takes the frame and gives whether the
    // child is left unwinding.
    check(Helper::HostCall {
        module: "hd:stage".into(),
        method: "open".into(),
        args: vec![HostArg::Scalar(Val::I32)],
        result: hd_wasm::testing::boundary::CallRes::Handle(hd_wasm::testing::boundary::LHandle {
            vtable: 0,
            wrap: Hash128(9),
            release: None,
        }),
        owned: None,
    });
    check(Helper::CancelChild);
    let args = vec![
        HostArg::Scalar(Val::I64),
        HostArg::Buf(every_boundary_type()),
    ];
    let vals: Vec<_> = args.iter().flat_map(HostArg::vals).collect();
    let mut offset: u32 = 0;
    let leaves = vals
        .iter()
        .map(|&val| {
            let bytes = u8::try_from(val.bytes()).unwrap_or(8);
            let align = u32::from(bytes);
            offset = offset.div_ceil(align) * align;
            let leaf = hd_wasm::testing::layout::Leaf {
                offset,
                val,
                bytes,
                signed: false,
            };
            offset += align;
            leaf
        })
        .collect();
    let area = Elem {
        size: offset,
        leaves,
        counted: hd_wasm::testing::rt::Counted::None,
        parts: vec![],
        cyclic: false,
        leaf: false,
    };
    let cold = |res| Helper::HostCold {
        module: "hd:Probe".into(),
        method: "shape".into(),
        args: args.clone(),
        area: area.clone(),
        counts: Box::new(HostCounts {
            borrowed: Vec::new(),
            owned: Vec::new(),
        }),
        res,
    };
    for helper in [
        Helper::HostPrim {
            name: "string_upper".into(),
            result: None,
        },
        Helper::HostPrim {
            name: "snapshot_update".into(),
            result: Some(Val::I32),
        },
    ] {
        check(helper);
    }
    // A string crosses as its bytes and length: two parameters.
    check(Helper::HostCold {
        module: "hd:Probe".into(),
        method: "text".into(),
        args: vec![HostArg::Str],
        area: Elem {
            size: 8,
            leaves: vec![word(0), word(4)],
            ..area.clone()
        },
        counts: Box::default(),
        res: HostRes::Void,
    });
    for res in [
        HostRes::Void,
        HostRes::Tags,
        HostRes::Buf(every_boundary_type()),
    ] {
        check(cold(res.clone()));
        for blocking in [false, true] {
            check(Helper::HostPoll {
                blocking,
                module: "hd:Probe".into(),
                method: "shape".into(),
                args: args.clone(),
                area: area.clone(),
                res: res.clone(),
            });
            check(Helper::HostDrive {
                blocking,
                module: "hd:Probe".into(),
                method: "shape".into(),
                args: args.clone(),
                area: area.clone(),
                counts: Box::new(HostCounts {
                    borrowed: Vec::new(),
                    owned: Vec::new(),
                }),
                res: res.clone(),
            });
            let mut params = vec![Val::I32];
            params.extend_from_slice(&vals);
            check(Helper::Drive {
                blocking,
                cold: Box::new(cold(res.clone())),
                params,
                results: res.vals(),
            });
        }
    }
    for result in [
        hd_wasm::testing::boundary::CallRes::Void,
        hd_wasm::testing::boundary::CallRes::Scalar(Val::I64),
        hd_wasm::testing::boundary::CallRes::Buf(every_boundary_type()),
    ] {
        let results = match &result {
            hd_wasm::testing::boundary::CallRes::Void => vec![],
            hd_wasm::testing::boundary::CallRes::Scalar(value) => vec![*value],
            hd_wasm::testing::boundary::CallRes::Buf(ty) => ty.vals(),
            hd_wasm::testing::boundary::CallRes::Handle(_) => vec![Val::I32, Val::I32],
        };
        let inner = Helper::HostCall {
            module: "hd:Probe".into(),
            method: "shape".into(),
            args: args.clone(),
            result,
            owned: None,
        };
        check(inner.clone());
        for ctx in [false, true] {
            check(Helper::HandleSlot {
                inner: Box::new(inner.clone()),
                params: vals.clone(),
                ctx,
                results: results.clone(),
            });
        }
    }
}

/// Dead data may disappear from initialization, while live interior addresses
/// and mutable zero slots retain their exact linear-memory addresses.
#[test]
fn unreachable_static_bytes_leave_live_addresses_and_zero_slots_intact() -> Result<(), String> {
    use hd_wasm::testing::op::Op as Instruction;
    let mut m = Module::default();
    let dead = m.static_bytes(&[b'x'; 96], 1);
    let live = m.static_bytes(&[b'y'; 64], 8);
    let slot = m.static_slot(24, 8);
    let [dead_at, live_at, slot_at] = [dead, live, slot].map(|a| m.static_address(a) as usize);
    let mut unused = m.func("unused_literal", vec![], vec![Val::I32]);
    unused.static_addr(dead);
    m.define(Sym::Inst(Hash128(7991)), unused);
    let mut f = m.func("live_literal", vec![], vec![Val::I32]);
    f.static_addr(live + 7);
    f.op(Instruction::I32Load8U(wasm_encoder::MemArg {
        offset: 0,
        align: 0,
        memory_index: 0,
    }));
    let key = Sym::Inst(Hash128(7992));
    m.define(key.clone(), f);
    m.export("read", key);
    let bytes = m.finish().map_err(|e| format!("{e:?}"))?;
    validate(&bytes);
    let end = (dead_at + 96).max(live_at + 64).max(slot_at + 24);
    let mut image = vec![0u8; end];
    for payload in wasmparser::Parser::new(0).parse_all(&bytes) {
        if let wasmparser::Payload::DataSection(section) = payload.map_err(|e| e.to_string())? {
            for segment in section {
                let segment = segment.map_err(|e| e.to_string())?;
                let wasmparser::DataKind::Active { offset_expr, .. } = segment.kind else {
                    return Err("ordinary initialization must be active".to_owned());
                };
                let op = offset_expr
                    .get_operators_reader()
                    .read()
                    .map_err(|e| e.to_string())?;
                let wasmparser::Operator::I32Const { value } = op else {
                    return Err("ordinary data must have a constant offset".to_owned());
                };
                let start = value.cast_unsigned() as usize;
                image[start..start + segment.data.len()].copy_from_slice(segment.data);
            }
        }
    }
    assert!(image[dead_at..dead_at + 96].iter().all(|b| *b == 0));
    assert!(image[live_at..live_at + 64].iter().all(|b| *b == b'y'));
    assert!(image[slot_at..slot_at + 24].iter().all(|b| *b == 0));
    Ok(())
}

/// Constant propagation can remove an initializer while its static pointer
/// survives in a reader which had no static operands before optimization.
#[test]
fn a_folded_initializer_keeps_its_forwarded_literal() -> Result<(), String> {
    use hd_wasm::testing::{module::Global, op::Op as I};
    let mut m = Module::default();
    let text = b"forwarded literal survives its removed initializer";
    let at = m.static_bytes(text, 1);
    let global = Global::Storage(Hash128(7993), 0, Val::I32);
    let init_key = Hash128(7994);
    let mut init = m.func("init_literal", vec![], vec![]);
    init.static_addr(at);
    init.global_set(global);
    m.define(Sym::Inst(init_key), init);
    m.facts_mut().init_insts.push(init_key);
    m.export(
        "hd.init",
        Sym::Helper(Helper::EntryInit {
            inits: vec![(init_key, false)],
        }),
    );
    let mut read = m.func("read_literal", vec![], vec![Val::I32]);
    read.global_get(global);
    read.op(I::I32Load8U(wasm_encoder::MemArg {
        offset: 0,
        align: 0,
        memory_index: 0,
    }));
    let read_key = Sym::Inst(Hash128(7995));
    m.define(read_key.clone(), read);
    m.export("read", read_key);
    let bytes = m.finish().map_err(|e| format!("{e:?}"))?;
    validate(&bytes);
    let mut found = false;
    for payload in wasmparser::Parser::new(0).parse_all(&bytes) {
        if let wasmparser::Payload::DataSection(section) = payload.map_err(|e| e.to_string())? {
            for segment in section {
                let segment = segment.map_err(|e| e.to_string())?;
                found |= segment
                    .data
                    .windows(text.len())
                    .any(|window| window == text);
            }
        }
    }
    assert!(found);
    Ok(())
}

/// Session mode disables both quiet-init elision and acyclic init filtering.
/// Identical init lists/flags therefore reuse one helper over shared globals.
#[test]
fn session_entry_init_reuses_keyed_initializers_and_forbid_flags() -> Result<(), String> {
    use hd_wasm::testing::module::Global;
    use hd_wasm::testing::op::Op as I;
    let trace = Global::Storage(Hash128(8010), 0, Val::I32);
    let first = Hash128(8011);
    let second = Hash128(8012);
    let define = |m: &mut Module| {
        for (key, digit) in [(first, 1), (second, 2)] {
            let mut f = m.func("record_init", vec![], vec![]);
            f.global_get(trace);
            f.i32(100);
            f.op(I::I32Mul);
            f.i32(digit);
            f.op(I::I32Add);
            f.global_get(Global::Forbid);
            f.i32(10);
            f.op(I::I32Mul);
            f.op(I::I32Add);
            f.global_set(trace);
            m.define(Sym::Inst(key), f);
            m.facts_mut().init_insts.push(key);
        }
    };
    let entry = |flipped: bool| {
        Sym::Helper(Helper::EntryInit {
            inits: vec![(first, !flipped), (second, flipped)],
        })
    };
    let mut base = Module::default();
    define(&mut base);
    base.facts_mut().cycle_insts.insert(first);
    base.export("hd.init", entry(false));
    let mut read = base.func("read_trace", vec![], vec![Val::I32]);
    read.global_get(trace);
    let read_key = Sym::Inst(Hash128(8013));
    base.define(read_key.clone(), read);
    base.export("read", read_key);
    let mut reset = base.func("reset_trace", vec![], vec![]);
    reset.i32(0);
    reset.global_set(trace);
    let reset_key = Sym::Inst(Hash128(8014));
    base.define(reset_key.clone(), reset);
    base.export("reset", reset_key);
    let (base, manifest) = base.finish_session(true).map_err(|e| format!("{e:?}"))?;
    let mut reuse = Module::default();
    define(&mut reuse);
    reuse.facts_mut().cycle_insts.insert(second);
    reuse.export("hd.init", entry(false));
    let (reuse, next) = reuse
        .finish_extension(&manifest)
        .map_err(|e| format!("{e:?}"))?;
    let mut changed = Module::default();
    define(&mut changed);
    changed.export("hd.init", entry(true));
    let (changed, _) = changed
        .finish_extension(&next)
        .map_err(|e| format!("{e:?}"))?;
    for wasm in [&base.wasm, &reuse.wasm, &changed.wasm] {
        validate(wasm);
    }
    let imported_init = |wasm: &[u8]| -> Result<bool, String> {
        let mut functions = 0;
        let mut init = None;
        for payload in wasmparser::Parser::new(0).parse_all(wasm) {
            let payload = payload.map_err(|e| e.to_string())?;
            if let wasmparser::Payload::ImportSection(section) = payload {
                for import in section.into_imports() {
                    if matches!(
                        import.map_err(|e| e.to_string())?.ty,
                        wasmparser::TypeRef::Func(_)
                    ) {
                        functions += 1;
                    }
                }
            } else if let wasmparser::Payload::ExportSection(section) = payload {
                for export in section {
                    let export = export.map_err(|e| e.to_string())?;
                    if export.name == "hd.init" {
                        init = Some(export.index);
                    }
                }
            }
        }
        Ok(init.ok_or("missing hd.init")? < functions)
    };
    assert!(
        imported_init(&reuse.wasm)?,
        "identical session init must be imported"
    );
    assert!(
        !imported_init(&changed.wasm)?,
        "changed forbid flags need a new helper"
    );
    let script = format!(
        r"
const runtime = {{panic() {{ throw Error('unexpected frame overflow'); }}, stderr() {{}}}};
const base = new WebAssembly.Instance(new WebAssembly.Module(new Uint8Array({base:?})), {{'hd:rt': runtime}}).exports;
base['hd.init']();
if (base.read() !== 1102) throw Error('base init order or forbid flag');
const reuse = new WebAssembly.Instance(new WebAssembly.Module(new Uint8Array({reuse:?})), {{
  'hd:session:0': base,
  'hd:session': {{data: new WebAssembly.Global({{value:'i32', mutable:false}}, 4096)}},
}}).exports;
base.reset(); reuse['hd.init']();
if (base.read() !== 1102) throw Error('reused init missed shared state or flags');
const changed = new WebAssembly.Instance(new WebAssembly.Module(new Uint8Array({changed:?})), {{
  'hd:session:0': base, 'hd:session:1': reuse,
  'hd:session': {{data: new WebAssembly.Global({{value:'i32', mutable:false}}, 8192)}},
}}).exports;
base.reset(); changed['hd.init']();
if (base.read() !== 112) throw Error('new init flags were not applied');
",
        base = base.wasm,
        reuse = reuse.wasm,
        changed = changed.wasm
    );
    run_session_node(&script);
    Ok(())
}

/// A page-rounded allocator makes every allocation's spare room explicit.
/// Count actual buffer changes while executing the ordinary list helpers.
#[test]
fn lists_use_the_allocators_room_before_reallocating() -> Result<(), Box<dyn std::error::Error>> {
    use hd_wasm::testing::module::{BUF, HEAP, mem};
    use hd_wasm::testing::op::Op as I;
    use std::io::Write;
    let mut m = Module::new(&runtime());
    define_runtime(&mut m);
    let elem = |size| Elem {
        size,
        leaves: vec![],
        counted: hd_wasm::testing::rt::Counted::None,
        parts: vec![],
        cyclic: false,
        leaf: false,
    };
    // Record each allocation's byte size in the exchange memory, indexed by
    // its first page. Test blocks span whole pages and never share a page.
    let mut alloc = m.func("page_alloc", vec![Val::I32], vec![Val::I32]);
    let size = alloc.local(Val::I32);
    let block = alloc.local(Val::I32);
    // Record huge requests and trap before reserving memory or copying.
    // This executes the emitted capacity clamp without a multi-GiB heap.
    alloc.get(0);
    alloc.u32(131_072);
    alloc.op(I::I32GtU);
    alloc.op(I::If(wasm_encoder::BlockType::Empty));
    alloc.i32(0);
    alloc.get(0);
    alloc.op(I::I32Store(mem(BUF, 0, 2)));
    alloc.op(I::Unreachable);
    alloc.op(I::End);
    alloc.get(0);
    alloc.i32(65535);
    alloc.op(I::I32Add);
    alloc.i32(-65536);
    alloc.op(I::I32And);
    alloc.op(I::LocalTee(size));
    alloc.helper(Helper::Alloc);
    alloc.set(block);
    alloc.get(block);
    alloc.i32(16);
    alloc.op(I::I32ShrU);
    alloc.i32(4);
    alloc.op(I::I32Mul);
    alloc.get(size);
    alloc.op(I::I32Store(mem(BUF, 0, 2)));
    alloc.get(block);
    m.define(Sym::Inst(m.runtime.alloc), alloc);
    let mut bytes = m.func("page_bytes", vec![Val::I32], vec![Val::I32]);
    bytes.get(0);
    bytes.i32(16);
    bytes.op(I::I32ShrU);
    bytes.i32(4);
    bytes.op(I::I32Mul);
    bytes.op(I::I32Load(mem(BUF, 0, 2)));
    m.define(Sym::Inst(m.runtime.block_bytes), bytes);
    for size in [0, 3, 4] {
        m.export(
            format!("new{size}"),
            Sym::Helper(Helper::ListBuf { elem: elem(size) }),
        );
    }
    let mut push = m.func("push", vec![Val::I32; 2], vec![Val::I32]);
    let block = push.local(Val::I32);
    let len = push.local(Val::I32);
    push.get(0);
    push.helper(Helper::ListGrow { elem: elem(4) });
    push.op(I::LocalTee(block));
    push.op(I::I32Load(mem(
        HEAP,
        u64::from(hd_wasm::testing::rt::LIST_LEN),
        2,
    )));
    push.set(len);
    push.get(block);
    push.get(len);
    push.i32(4);
    push.op(I::I32Mul);
    push.op(I::I32Add);
    push.get(1);
    push.op(I::I32Store(mem(
        HEAP,
        u64::from(hd_wasm::testing::rt::LIST_ELEMS),
        2,
    )));
    push.get(block);
    push.get(len);
    push.i32(1);
    push.op(I::I32Add);
    push.op(I::I32Store(mem(
        HEAP,
        u64::from(hd_wasm::testing::rt::LIST_LEN),
        2,
    )));
    push.get(block);
    m.define(Sym::Inst(Hash128(99101)), push);
    m.export("push", Sym::Inst(Hash128(99101)));
    for (name, offset) in [("capacity", 0), ("length", hd_wasm::testing::rt::LIST_LEN)] {
        let mut f = m.func(name, vec![Val::I32], vec![Val::I32]);
        f.get(0);
        f.op(I::I32Load(mem(HEAP, u64::from(offset), 2)));
        let sym = Sym::Inst(Hash128(99102 + u128::from(offset)));
        m.define(sym.clone(), f);
        m.export(name, sym);
    }
    let mut read = m.func("at", vec![Val::I32; 2], vec![Val::I32]);
    read.get(0);
    read.get(1);
    read.i32(4);
    read.op(I::I32Mul);
    read.op(I::I32Add);
    read.op(I::I32Load(mem(
        HEAP,
        u64::from(hd_wasm::testing::rt::LIST_ELEMS),
        2,
    )));
    m.define(Sym::Inst(Hash128(99110)), read);
    m.export("at", Sym::Inst(Hash128(99110)));
    let mut full = m.func("set_full", vec![Val::I32; 2], vec![]);
    for offset in [0, hd_wasm::testing::rt::LIST_LEN] {
        full.get(0);
        full.get(1);
        full.op(I::I32Store(mem(HEAP, u64::from(offset), 2)));
    }
    m.define(Sym::Inst(Hash128(99111)), full);
    m.export("set_full", Sym::Inst(Hash128(99111)));
    let mut request = m.func("last_request", vec![], vec![Val::I32]);
    request.i32(0);
    request.op(I::I32Load(mem(BUF, 0, 2)));
    m.define(Sym::Inst(Hash128(99112)), request);
    m.export("last_request", Sym::Inst(Hash128(99112)));
    for size in [0, 4, 1_500_000_000] {
        m.export(
            format!("grow{size}"),
            Sym::Helper(Helper::ListGrow { elem: elem(size) }),
        );
    }
    let wasm = m.finish()?;
    validate(&wasm);
    // cost: one Node process pushes/reads 16,379 fixed values; no repository scan.
    let mut child=hd_testkit::node::command().args(["--input-type=module","-e",r"
        import assert from 'node:assert/strict';
        const chunks=[];for await(const c of process.stdin)chunks.push(c);
        const module=await WebAssembly.compile(Buffer.concat(chunks));
        const imports={};for(const i of WebAssembly.Module.imports(module)){imports[i.module]??={};imports[i.module][i.name]=()=>{throw Error('unexpected import '+i.module+'.'+i.name)};}
        const {exports:e}=await WebAssembly.instantiate(module,imports);
        let b=e.new4(4), blocks=1;
        for(let i=0;i<10000;i++){const next=e.push(b,i);if(next!==b)blocks++;b=next;}
        assert.equal(e.length(b),10000);
        assert.equal(blocks,1,'no reallocation within the page capacity');
        assert.equal(e.capacity(b),16378);
        assert.equal(e.capacity(e.new3(1)),21837,'capacity floors non-power-of-two element sizes');
        assert.equal(e.capacity(e.new0(1))>>>0,0xffffffff,'zero-sized elements need no byte room');
        const first=b;
        for(let i=10000;i<16378;i++){b=e.push(b,i);assert.equal(b,first);}
        b=e.push(b,16378);assert.notEqual(b,first,'a full page grows');
        assert.equal(e.capacity(b),32762);
        for(let i=0;i<16379;i++)assert.equal(e.at(b,i),i,'growth preserves each element');
        e.set_full(b,Math.floor((0xffffffff-24)/4));
        assert.throws(()=>e.grow4(b),/unexpected import/,'maximum-length growth takes the panic path before copying');
        const most=Math.floor((0xffffffff-24)/4), threshold=Math.ceil((most-4)/2);
        e.set_full(b,threshold-1);
        assert.throws(()=>e.grow4(b),WebAssembly.RuntimeError);
        assert.equal(e.last_request()>>>0,(2*(threshold-1)+4)*4+24,'unclamped geometric request');
        e.set_full(b,threshold);
        assert.throws(()=>e.grow4(b),WebAssembly.RuntimeError);
        assert.equal(e.last_request()>>>0,most*4+24,'growth clamps before multiplication');
        e.set_full(b,0);
        assert.throws(()=>e.grow1500000000(b),WebAssembly.RuntimeError);
        assert.equal(e.last_request()>>>0,3000000024,'layouts with capacity below four clamp safely');
        const z=e.new0(1);e.set_full(z,-1);
        assert.throws(()=>e.grow0(z),/unexpected import/,'zero-sized length overflow takes the panic path');
        console.log(JSON.stringify({blocks,capacity:e.capacity(b),three:e.capacity(e.new3(1)),zero:e.capacity(e.new0(1))>>>0}));
    "])
    // cost: the same single process executes the bounded helper test above.
    .stdin(std::process::Stdio::piped()).spawn()?;
    child
        .stdin
        .take()
        .ok_or("Node stdin was not piped")?
        .write_all(&wasm)?;
    assert!(child.wait()?.success());
    Ok(())
}

#[test]
fn symbolic_descriptors_fold_their_constant_addends() {
    use hd_wasm::testing::module::{DescriptorKey, Ins};
    use hd_wasm::testing::op::Op as I;
    for addend in [0, 1, i32::MIN + 1] {
        let mut m = Module::default();
        let glue = Sym::Inst(Hash128(9));
        let release = m.func("release", vec![Val::I32], vec![]);
        m.define(glue.clone(), release);
        let main = Sym::Inst(Hash128(7));
        let mut f = m.func("main", vec![], vec![Val::I32]);
        f.glue(glue);
        let Some(Ins::Glue(id)) = f.body.pop() else {
            panic!("glue instruction");
        };
        f.push(Ins::Descriptor(id, DescriptorKey::default()));
        f.i32(addend);
        f.op(I::I32Add);
        m.define(main.clone(), f);
        m.export("value", main);
        // ruled out: undefined symbols; both referenced functions are defined above.
        let wasm = m.finish().expect("link");
        validate(&wasm);
        let mut adds = 0;
        let mut constants = Vec::new();
        // ruled out: malformed module sections; validate accepted these bytes above.
        for payload in wasmparser::Parser::new(0).parse_all(&wasm) {
            if let wasmparser::Payload::CodeSectionEntry(body) = payload.expect("payload") {
                // ruled out: malformed operators; the same body passed validation.
                for op in body.get_operators_reader().expect("operators") {
                    match op.expect("operator") {
                        wasmparser::Operator::I32Add => adds += 1,
                        wasmparser::Operator::I32Const { value } => constants.push(value),
                        _ => {}
                    }
                }
            }
        }
        assert_eq!(adds, 0, "addend {addend}");
        assert_eq!(constants, [addend]);
    }
}

/// Width and nested control flow grow the instruction count, never the
/// number of visits per instruction or the native call depth.
#[test]
fn null_release_compaction_visits_each_initializer_instruction_once() {
    use hd_wasm::testing::{module::drop_null_releases, op::Op as I};
    for width in [250usize, 1000] {
        let mut m = Module::default();
        let depth = 20;
        let mut instructions = 0;
        for index in 0..width {
            let key = Sym::Inst(Hash128(30_010 + index as u128));
            let id = m.symbols.intern(key.clone());
            let mut f = m.func("init", vec![], vec![]);
            for _ in 0..depth {
                f.op(I::Block(wasm_encoder::BlockType::Empty));
                for helper in [Helper::ReleaseRef, Helper::ReleaseKnown] {
                    f.i32(0);
                    f.helper(helper);
                }
                f.i32(0);
                f.call(Sym::Shim(Hash128(30_001), false, 1, false));
            }
            for _ in 0..depth {
                f.op(I::End);
            }
            instructions += f.body.len();
            f.origins = Some(vec![Some(7); f.body.len()]);
            m.define(key, f);
            assert!(drop_null_releases(&mut m, id));
        }
        assert_eq!(m.null_release_work, (width, instructions));
    }
}

#[test]
fn null_release_compaction_keeps_non_null_hooked_and_ordinary_calls() {
    use hd_wasm::testing::module::drop_null_releases;
    let mut m = Module::default();
    let key = Sym::Inst(Hash128(30_002));
    let id = m.symbols.intern(key.clone());
    let mut f = m.func("init", vec![], vec![]);
    for helper in [Helper::ReleaseRef, Helper::ReleaseKnown] {
        f.i32(8);
        f.helper(helper);
    }
    for callee in [
        Sym::Shim(Hash128(30_003), false, 1, true),
        Sym::Shim(Hash128(30_003), true, 1, false),
        Sym::Inst(Hash128(30_004)),
    ] {
        f.i32(0);
        f.call(callee);
    }
    let instructions = f.body.len();
    m.define(key, f);
    assert!(!drop_null_releases(&mut m, id));
    assert_eq!(m.null_release_work, (1, instructions));
}

#[test]
fn null_release_compaction_preserves_checked_observations() {
    use hd_wasm::testing::module::drop_null_releases;
    let mut m = Module::default();
    m.facts_mut().runtime.checked = Some(hd_wasm::Checked {
        live: Hash128(0),
        audit: Hash128(0),
        retained: Hash128(0),
        released: Hash128(0),
        observe_unique: Hash128(0),
        unique_checks: Hash128(0),
        no_op_counts: Hash128(0),
        skipped_test: Hash128(0),
        skipped_tests: Hash128(0),
        report: None,
    });
    let key = Sym::Inst(Hash128(30_005));
    let id = m.symbols.intern(key.clone());
    let mut f = m.func("init", vec![], vec![]);
    for helper in [Helper::ReleaseRef, Helper::ReleaseKnown] {
        f.i32(0);
        f.helper(helper);
    }
    f.i32(0);
    f.call(Sym::Shim(Hash128(30_006), false, 1, false));
    m.define(key, f);
    assert!(!drop_null_releases(&mut m, id));
    assert_eq!(m.null_release_work, (0, 0));
}

/// Drive the actual linker policy, not only the local peephole: both
/// initializer names lose their no-op body and the entry's call of it.
#[test]
fn the_linker_folds_null_releases_for_both_initializer_names() -> Result<(), String> {
    for name in ["user/init.init", "std/fixture/init.init"] {
        let mut m = Module::default();
        m.facts_mut().optimized = true;
        let key = Hash128(30_007);
        let mut f = m.func(name, vec![], vec![]);
        for helper in [Helper::ReleaseRef, Helper::ReleaseKnown] {
            f.i32(0);
            f.helper(helper);
        }
        m.define(Sym::Inst(key), f);
        m.facts_mut().init_insts.push(key);
        m.export(
            "hd.init",
            Sym::Helper(Helper::EntryInit {
                inits: vec![(key, false)],
            }),
        );
        let mapped = m.finish_with_origins().map_err(|e| format!("{e:?}"))?;
        validate(&mapped.wasm);
        assert!(
            mapped
                .functions
                .iter()
                .all(|function| function.name != name)
        );
    }
    Ok(())
}
