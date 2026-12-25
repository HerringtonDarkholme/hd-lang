//! Generated complexity guards for #1531. The counter belongs to the stage
//! under test. Sizes include the historical stack and retry regressions.

use std::fmt::Write as _;

use hd_driver::{Goal, Output, Packages, build, build_packages};
use hd_project::MemorySources;
use hd_testkit::programs::{
    alias_chain, bound_dispatch_impls, doubled_tuple, enum_match, literal_match, nested,
    omitted_result_chain, option_nest, param_alias_chain, ring, string_match, sum,
    trait_value_dispatch_impls, tuple_nest, wide, wide_struct,
};

fn compile(source: &str, goal: &Goal) -> Output {
    compile_with(source, goal, &Packages::default())
}

fn compile_with(source: &str, goal: &Goal, packages: &Packages<'_>) -> Output {
    compile_in(MemorySources::default(), source, goal, packages)
}

fn compile_in(
    mut src: MemorySources,
    source: &str,
    goal: &Goal,
    packages: &Packages<'_>,
) -> Output {
    src.insert("main.hd", source);
    let store = crate::warm_store();
    let host = hd_testkit::serial_host(&src, &store);
    build_packages(&host, "app", packages, goal)
}

// Solver: a concrete projection's normal form is memoized per (part,
// binding depth) within a query, so #1984's chain instantiated at a
// concrete type, `A{n}[Src]`, whose `Src::Item` leaves the pool shares
// along 2^n paths, normalizes each distinct part once. Unmemoized, 24
// levels took 11.6 s and 200 did not finish.
#[test]
fn a_concrete_alias_chain_normalizes_each_shared_part_once() {
    on_test_stack(|| {
        let work = |n| {
            let src = param_alias_chain(n).replace(
                "fn id[",
                "struct Src: pass\n\nimpl Source for Src:\n    type Item = i32\n\nfn id[",
            );
            let src = format!("{src}fn concrete(x: A{n}[Src]) -> void: pass\n");
            let (out, nodes) = hd_types::work::count_type_nodes(|| compile(&src, &Goal::Analyze));
            assert!(out.diags.is_empty(), "{n}: {}", out.render());
            nodes
        };
        work(1);
        let (small, large) = (work(20), work(200));
        assert!(
            small > 0 && large <= small * 10 * 5 / 4,
            "type nodes for 20 and 200 levels: {small} and {large}"
        );
    });
}

// Resolver: #2135, the alias and supertrait components are one iterative
// walk (`hd_base::scc`). Declared top first, a 20,000-alias chain is a
// 20,000-deep walk from its first item: it checks on a 256 KiB stack.
#[test]
fn a_top_first_alias_chain_checks_on_a_small_stack() {
    std::thread::Builder::new()
        .stack_size(256 << 10)
        .spawn(|| {
            let n = 20_000;
            let mut src = String::new();
            for i in (1..=n).rev() {
                let _ = writeln!(src, "type A{i} = List[A{}]", i - 1);
            }
            let _ = writeln!(src, "type A0 = i32\nfn f(x: A{n}) -> A{n}: x");
            let out = compile(&src, &Goal::Analyze);
            let mut codes: Vec<&str> = out.diags.code.iter().map(|c| c.as_str()).collect();
            codes.dedup();
            assert_eq!(codes, ["type-too-large"], "{}", out.render());
        })
        .expect("thread")
        .join()
        .expect("no stack overflow");
}

// Checker: #2161, the type walks a value's conversion takes keep their own
// stacks: a value that weakens `*mut i32` to `*i32` under 990 levels of
// `List` checks on a 96 KiB stack, through the variance walk
// (`Ck::variance_fits`, `readonly_reference_fits`, `perm_fits`), the
// nested rows (`Ck::solve_nested_rows`), the escape check
// (`local_refs::escape_in`) and the cache entry's type rows
// (`TableWriter::ty`, #2423). A program 5 levels deep needs the same stack.
#[test]
fn a_variance_at_the_type_depth_checks_on_a_small_stack() {
    let n = 990;
    let mut src = String::from("type A0 = *mut i32\ntype B0 = *i32\n");
    for i in 1..=n {
        let _ = writeln!(
            src,
            "type A{i} = List[A{}]\ntype B{i} = List[B{}]",
            i - 1,
            i - 1
        );
    }
    let _ = writeln!(src, "fn f(x: A{n}) -> B{n}: x");
    std::thread::Builder::new()
        .stack_size(96 << 10)
        .spawn(move || {
            let out = compile(&src, &Goal::Analyze);
            assert!(out.diags.code.is_empty(), "{}", out.render());
        })
        .expect("thread")
        .join()
        .expect("no stack overflow");
}

#[test]
fn an_alias_chain_at_the_type_depth_checks_and_one_more_is_too_large() {
    let codes = |n: u32| {
        let out = compile(&alias_chain(n as usize, false), &Goal::Analyze);
        let mut codes: Vec<&str> = out.diags.code.iter().map(|c| c.as_str()).collect();
        codes.dedup();
        codes
    };
    assert!(codes(hd_base::limits::TYPE_DEPTH).is_empty());
    assert_eq!(codes(hd_base::limits::TYPE_DEPTH + 1), ["type-too-large"]);
}

// Solver: #2013, a generic call whose argument is an instance of a
// declaration that holds itself (`keep(h)` with `h: G[i32]?`) asks `Copy`
// of it, and the row's walk of the instance's fields never ended. The row
// stops at such an instance (`hd_check::value::SolverDecls`), as the
// ownership walk does: the proof costs a few types once per run.
/// `struct G[T]` with two fields that grow its argument, `struct H`
/// holding `G[i32]`, and `n` bodies passing a `G[i32]?` and an `H?` to a
/// generic function.
fn growing_generic_calls(n: usize) -> String {
    let mut s = String::from(
        "struct G[T]:\n    x: G[(T, T)]\n    y: G[(T, bool)]\n\nstruct H:\n    g: G[i32]\n\
         \nfn keep[T](t: T) -> T:\n    t\n",
    );
    for i in 0..n {
        let _ = writeln!(
            s,
            "\nfn use{i}():\n    let g: G[i32]? = .None\n    let h: H? = .None\n    \
             let u = keep(g)\n    let v = keep(h)"
        );
    }
    s
}

#[test]
fn generic_calls_on_a_growing_instance_prove_copy_once_per_run() {
    let work = |n| {
        let (out, nodes) =
            hd_types::work::count_type_nodes(|| compile(&growing_generic_calls(n), &Goal::Analyze));
        let codes: Vec<&str> = out.diags.code.iter().map(|c| c.as_str()).collect();
        assert_eq!(
            codes,
            ["recursive-value-type"],
            "{n} bodies: {}",
            out.render()
        );
        nodes
    };
    work(1);
    // The run's memo keeps each closed proof, so the bodies after the
    // first add nothing: the walk entered `G[i32]`'s fields without end.
    let (small, large) = (work(100), work(1000));
    assert!(
        small > 0 && large <= small + 100,
        "type nodes for 100 and 1,000 bodies with generic calls: {small} and {large}",
    );
}

fn interpolation(n: usize) -> String {
    format!(
        "fn run(value: i32) -> string:\n    \"{}\"\n\npub fn main() -> void $ Console:\n    println(run(1))\n",
        "part ${value} ".repeat(n)
    )
}

#[test]
fn interpolation_emitted_operators() -> Result<(), wasmparser::BinaryReaderError> {
    check_operators(interpolation, 1250, 5000, 0)?;
    Ok(())
}

// Runtime dispatch is a different subject from checker exhaustiveness:
// constant-result arms may correctly become TagMap expressions (#3039).
// Keep a live parameter in one arm so the backend must emit dispatch.
// Three whole-string replacements are linear in generated source bytes.
fn enum_dispatch(n: usize) -> String {
    enum_match(n)
        .replace(
            "fn run(code: Code) -> i32:",
            "fn run(code: Code, seed: i32) -> i32:",
        )
        .replace(".V0 => 0", ".V0 => seed")
        .replace("run(Code.V0)", "run(Code.V0, 0)")
}

fn generic_instances(n: usize) -> String {
    format!(
        "struct Wrap[T]:\n    inner: T\n\nfn wrap[T](value: T) -> Wrap[T]:\n    Wrap {{ inner: value }}\n\nfn run(value: i32) -> i32:\n    nested := {}value{}\n    nested{}\n\npub fn main() -> void $ Console:\n    println(run(1))\n",
        "wrap(".repeat(n),
        ")".repeat(n),
        ".inner".repeat(n),
    )
}

fn moves_and_borrows(n: usize) -> String {
    let mut s = String::from(
        "fn keep(value: List[i32]) -> List[i32]: value\n\nfn size(value: &List[i32]) -> usize: value.len()\n\nfn run(seed: i32) -> usize:\n    let total: usize = 0\n",
    );
    for i in 0..n {
        let _ = writeln!(
            s,
            "    a{i} := [seed]\n    b{i} := keep(a{i})\n    total += size(&b{i})"
        );
    }
    s.push_str("    total\n\npub fn main() -> void $ Console:\n    println(run(1))\n");
    s
}

fn mutable_field_path(n: usize) -> String {
    let mut s = String::from("struct S0:\n    item: i32\n");
    for i in 1..=n {
        let _ = writeln!(s, "\nstruct S{i}:\n    child: S{}", i - 1);
    }
    let path = ".child".repeat(n);
    let _ = write!(
        s,
        "\nfn write(value: &mut S{n}) -> void:\n    value{path}.item += 1\n\npub fn main() -> void $ Console:\n    let mut root = ",
    );
    for i in (1..=n).rev() {
        let _ = write!(s, "S{i} {{ child: ");
    }
    let _ = writeln!(
        s,
        "S0 {{ item: 0 }}{}\n    write(&mut root)\n    println(root{path}.item)",
        " }".repeat(n),
    );
    s
}

fn captures(n: usize) -> String {
    let mut s = String::from("fn run(value: i32) -> i32:\n");
    for i in 0..n {
        let _ = writeln!(s, "    c{i} := value + {i}");
    }
    s.push_str("    step := fn() -> i32:\n        let total: i32 = 0\n");
    for i in 0..n {
        let _ = writeln!(s, "        total += c{i}");
    }
    s.push_str(
        "        total\n    step()\n\npub fn main() -> void $ Console:\n    println(run(1))\n",
    );
    s
}

/// A generated scale program: its name, its generator, and its small size.
type ScaleProgram<'a> = (&'a str, &'a dyn Fn(usize) -> String, usize);

/// The emitted module of `source`, built for its `main`: its size in
/// bytes and its function count, one per instance the build kept.
fn built_size(source: &str) -> (usize, usize) {
    let out = compile(
        source,
        &Goal::Program {
            entry: "main".into(),
        },
    );
    assert!(!out.diags.has_errors(), "{}", out.render());
    let wasm = out.wasm.unwrap_or_default();
    let mut functions = 0;
    for payload in wasmparser::Parser::new(0).parse_all(&wasm) {
        if let Ok(wasmparser::Payload::CodeSectionEntry(_)) = payload {
            functions += 1;
        }
    }
    (wasm.len(), functions)
}

/// #1800 draft 56: the scale programs the checker guards also build, and
/// their emitted bytes and instances grow at most linearly with their size
/// (a quarter's slack over the size ratio; std's runtime is a constant).
#[test]
fn scale_programs_build_linearly() {
    let programs: [ScaleProgram; 4] = [
        ("nested", &nested, 10),
        ("wide", &wide, 50),
        ("ring", &ring, 50),
        (
            "omitted-result chain",
            &|n| omitted_result_chain(n, true, false),
            50,
        ),
    ];
    for (name, generate, small) in programs {
        let large = 2 * small;
        let ((b0, f0), (b1, f1)) = (built_size(&generate(small)), built_size(&generate(large)));
        assert!(
            b1 > b0 && b1 * small <= 5 * b0 * large / 4,
            "{name}: {b0} and {b1} bytes at {small} and {large}",
        );
        assert!(
            f1 * small <= 5 * f0 * large / 4,
            "{name}: {f0} and {f1} functions at {small} and {large}",
        );
    }
}

/// #2820's generator: a program whose `prep!` makes `n` waiting calls, each
/// result live to the end, so every wait is a way out with the earlier ones
/// live.
fn waiting_prep(n: usize) -> String {
    let mut s = String::from(
        "use std.time.{Clock, ms, sleep}\nstruct P:\n    a: f64\n    b: f64\n    c: f64\n    \
         d: f64\n    e: f64\n    f: f64\n    name: string\n\n\
         fn place!(s: string, x: f64) -> P? $ Clock:\n    sleep!(ms(0))\n    \
         .Some(P { a: x, b: x, c: x, d: x, e: x, f: x, name: s })\n\n\
         fn prep!() -> List[P]? $ Clock:\n",
    );
    for i in 1..=n {
        let _ = writeln!(s, "    p{i} := place!(\"w{i}\", {i}.0)?");
    }
    s.push_str("    .Some([");
    for i in 1..=n {
        let _ = write!(s, "p{i}, ");
    }
    s.push_str(
        "])\n\npub fn main!() -> void $ Clock + Console:\n    \
                println(\"${prep!().map(fn(l): l.len()).unwrap_or(0)}\")\n",
    );
    s
}

/// The code bytes of the function whose debug name ends with `suffix`.
fn body_bytes(wasm: &[u8], suffix: &str) -> Result<usize, Box<dyn std::error::Error>> {
    use wasmparser::{BinaryReader, Name, NameSectionReader, Parser, Payload, TypeRef};
    let (mut imported, mut bodies, mut target) = (0, Vec::<usize>::new(), None::<usize>);
    for payload in Parser::new(0).parse_all(wasm) {
        match payload? {
            Payload::ImportSection(section) => {
                for import in section.into_imports() {
                    imported += usize::from(matches!(import?.ty, TypeRef::Func(_)));
                }
            }
            Payload::CodeSectionEntry(body) => bodies.push(body.as_bytes().len()),
            Payload::CustomSection(section) if section.name() == "name" => {
                let names = NameSectionReader::new(BinaryReader::new(
                    section.data(),
                    section.data_offset(),
                ));
                for subsection in names {
                    if let Name::Function(map) = subsection? {
                        for entry in map {
                            let entry = entry?;
                            if entry.name.ends_with(suffix) {
                                target = Some(entry.index as usize);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let at = target.ok_or("no such body")? - imported;
    Ok(bodies[at])
}

/// #2820: the ways out of a waiting function share their cleanup (an exit
/// chain, as rustc's `DropTree`), so its code grows linearly with its
/// waits: 4x the waits is at most 4.5x the bytes, 8.3x when each way out
/// copied it.
#[test]
fn waiting_function_code_grows_linearly_with_its_waits() -> Result<(), Box<dyn std::error::Error>> {
    let mut sizes = Vec::new();
    for n in [64, 256] {
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let out = compile(&waiting_prep(n), &goal);
        assert!(!out.diags.has_errors(), "{}", out.render());
        sizes.push(body_bytes(
            out.wasm.as_deref().ok_or("no program")?,
            "/prep#0",
        )?);
    }
    assert!(
        2 * sizes[1] <= 9 * sizes[0],
        "prep! bytes at 64 and 256 waits: {sizes:?}"
    );
    Ok(())
}

/// Backend: count Wasm operators and, separately, the width of switch tables.
fn operator_counts(source: &str) -> Result<(usize, u32), wasmparser::BinaryReaderError> {
    let out = compile(
        source,
        &Goal::Program {
            entry: "main".into(),
        },
    );
    assert!(!out.diags.has_errors(), "{}", out.render());
    assert!(out.wasm.is_some(), "{}", out.render());
    let mut ops = 0;
    let mut widest_table = 0;
    for payload in wasmparser::Parser::new(0).parse_all(out.wasm.as_deref().unwrap_or_default()) {
        if let wasmparser::Payload::CodeSectionEntry(body) = payload? {
            let mut reader = body.get_operators_reader()?;
            while !reader.eof() {
                let op = reader.read()?;
                ops += 1;
                if let wasmparser::Operator::BrTable { targets } = op {
                    widest_table = widest_table.max(targets.len());
                }
            }
        }
    }
    Ok((ops, widest_table))
}

fn check_operators(
    generate: fn(usize) -> String,
    small: usize,
    large: usize,
    min_table: u32,
) -> Result<(), wasmparser::BinaryReaderError> {
    let work = |n| operator_counts(&generate(n));
    let ((before, _), (after, table)) = (work(small)?, work(large)?);
    assert!(
        before > 0 && after > before && after * small <= 5 * before * large / 4,
        "emitted operators for {small} and {large}: {before} and {after}",
    );
    assert!(
        table >= min_table,
        "expected table of {min_table} arms, got {table}"
    );
    Ok(())
}

/// Runs `run` on a thread with a test thread's default stack, 2 MiB.
fn on_test_stack(run: impl FnOnce() + Send + 'static) {
    on_stack(2 << 20, run);
}

/// A work test at a tenth of the size its issue reported runs on a stack
/// about a tenth of a test thread's, so a native call per item still
/// overflows where the full size did on [`on_test_stack`]. Its counter
/// tells linear from quadratic at either size: a scan of every item per
/// item is still about n / 10 times the linear work at the larger size.
fn on_small_stack(run: impl FnOnce() + Send + 'static) {
    on_stack(256 << 10, run);
}

fn on_stack(bytes: usize, run: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(bytes)
        .spawn(run)
        .expect("thread")
        .join()
        .expect("no stack overflow");
}

/// Declarations far past the generic parameter limit: a trait with
/// 65,536 type parameters (with its `Self`, past every `u16` number), a
/// function with 70,000 lifetimes, and a struct whose field names its
/// 70,000th type parameter.
fn far_past_generic_limit(n: usize) -> String {
    let list = |f: &dyn Fn(usize) -> String, n: usize| (0..n).map(f).collect::<Vec<_>>().join(", ");
    let types = list(&|i| format!("T{i}"), n);
    let lifetimes = list(&|i| format!("'a{i}"), n);
    format!(
        "trait Big[{}]:\n    fn get(self) -> i32\n\nfn far[{lifetimes}](x: &'a{} i32) -> i32:\n    1\n\nstruct Wide[{types}]:\n    last: T{}\n",
        list(&|i| format!("T{i}"), 65_536),
        n - 1,
        n - 1,
    )
}

// Resolver: #1854, a declaration's generic parameters past
// `hd_base::limits::GENERIC_PARAMS` are one `too-many-generic-parameters`
// each, never a silent shared number or an arithmetic overflow.
#[test]
fn generic_parameters_far_past_the_limit_report_once_per_declaration() {
    on_test_stack(|| {
        let out = compile(&far_past_generic_limit(70_000), &Goal::Analyze);
        let codes: Vec<&str> = out.diags.code.iter().map(|c| c.as_str()).collect();
        assert_eq!(
            codes,
            ["too-many-generic-parameters"; 3],
            "{}",
            out.render()
        );
    });
}

#[test]
fn nested_generic_instantiation_emitted_operators() -> Result<(), wasmparser::BinaryReaderError> {
    check_operators(generic_instances, 5, 20, 0)
}

#[test]
fn ownership_moves_and_borrows_emitted_operators() -> Result<(), wasmparser::BinaryReaderError> {
    check_operators(moves_and_borrows, 100, 400, 0)
}

#[test]
fn mutable_field_path_emitted_operators() -> Result<(), wasmparser::BinaryReaderError> {
    let (short, _) = operator_counts(&mutable_field_path(5))?;
    let (long, _) = operator_counts(&mutable_field_path(20))?;
    // Field offsets are resolved at compile time, so the depth adds no Wasm.
    assert_eq!(short, long);
    Ok(())
}

#[test]
fn closure_capture_width_emitted_operators() -> Result<(), wasmparser::BinaryReaderError> {
    check_operators(captures, 250, 1000, 0)
}

#[test]
fn wide_match_dispatch_emitted_operators() -> Result<(), wasmparser::BinaryReaderError> {
    // The last exhaustive variant is the default, outside the indexed entries.
    check_operators(enum_dispatch, 500, 2000, 1999)
}

#[test]
fn trait_impl_width_coherence_pairs() {
    let (small, large) = (
        crate::coherence_scale::pairs(500),
        crate::coherence_scale::pairs(2000),
    );
    assert!(
        large <= small + 1500,
        "coherence pairs for 500 and 2000: {small} and {large}"
    );
}

/// Syntax: count each emitted interpolation part. Both sizes also type-check.
#[test]
fn interpolation_width_checks() {
    for width in [1250, 5000] {
        let source = interpolation(width);
        let out = compile(&source, &Goal::Analyze);
        assert!(!out.diags.has_errors(), "size {width}: {}", out.render());
        let parse = hd_testkit::parse(source.as_bytes());
        assert!(parse.is_ok(), "{:?}", parse.diagnostic_codes());
        let parts = parse
            .tokens
            .kind
            .iter()
            .filter(|kind| {
                matches!(
                    kind,
                    hd_syntax::TokenKind::StrMid | hd_syntax::TokenKind::StrTail
                )
            })
            .count();
        assert_eq!(parts, width);
    }
}

/// Syntax: the full expression parses before the #1678 checker failure.
#[test]
fn flat_addition_parses_with_linear_token_count() {
    let work = |n| {
        let parsed = hd_testkit::parse(sum(n).as_bytes());
        assert!(parsed.is_ok(), "{:?}", parsed.diagnostic_codes());
        parsed.tokens.len()
    };
    assert_eq!(work(10_000) - work(2500), 2 * (10_000 - 2500));
}

// Checker: #1777 and #1834, a projection past `PROJECTION_DEPTH` bindings
// (`trait.assoc.projection.depth`). `impl[T < Walk] Walk for S[T]: type
// Out = T::Out` takes one binding per `S`, so `S^70[A]::Out` needs 71, and
// the proof that `S^70[A]` implements `Walk` is past its own depth too
// (`trait.bound.depth.limit`). Each use reports one
// `trait-resolution-depth`: the first of the two it meets.
/// The chain's declarations, then `rest`, where `$S` stands for `S^70[A]`
/// and `$64` for `S^64[A]`.
fn projection_chain(rest: &str) -> String {
    let deep = |n| (0..n).fold(String::from("A"), |t, _| format!("S[{t}]"));
    let head = "trait Walk:\n    type Out\n\nstruct A:\n    x: i32\n\nimpl Walk for A:\n    type Out = i32\n\nstruct S[T]:\n    x: i32\n\nimpl[T < Walk] Walk for S[T]:\n    type Out = T::Out\n\nstruct W[T < Walk]:\n    v: T::Out\n\n";
    let rest = rest.replace("$S", &deep(70)).replace("$64", &deep(64));
    format!("{head}{rest}")
}

/// Each error's line and message, in content order.
fn errors_of(source: &str) -> Vec<(usize, String)> {
    let out = compile(source, &Goal::Analyze);
    (out.diags.content_order().into_iter())
        .filter(|&i| out.diags.severity[i] == hd_diag::Severity::Error)
        .map(|i| {
            let (_, line, _) = out.locate(out.diags.primary[i]);
            (line, out.diags.get_text(out.diags.message[i]).to_owned())
        })
        .collect()
}

#[test]
fn a_projection_past_the_binding_limit_is_reported_once_where_each_type_is_used() {
    // A message cuts a type below `SHOWN_TYPE_DEPTH` constructors (#1861):
    // the projection is one of them.
    let cut = |levels: usize| format!("{}...{}", "S[".repeat(levels), "]".repeat(levels));
    let depth = hd_iface::iface::SHOWN_TYPE_DEPTH as usize;
    let s70 = cut(depth);
    let past = format!(
        "normalizing `{}::Out` needs more than 64 nested associated-type bindings",
        cut(depth - 1)
    );
    let proof = |deep: &str| {
        format!("the proof that {deep} implements Walk needs more than 64 nested bounds")
    };
    // A header type: the projection-cycle walk of a parameter's type
    // meets the projection before the bound's proof.
    let header = errors_of(&projection_chain("fn h(x: W[$S]) -> void:\n    pass\n"));
    assert_eq!(header, [(19, past.clone())]);
    // A body value of the parameter's type, or the result's: the header
    // reported it.
    let body = errors_of(&projection_chain(
        "fn h(x: *W[$S]) -> void:\n    y := x\n    pass\n",
    ));
    assert_eq!(body, [(19, past.clone())]);
    // A body value of a type another item's header holds: one per item.
    let call = errors_of(&projection_chain(
        "fn mk() -> *W[$S]:\n    panic(\"\")\n\nfn h() -> void:\n    y := mk()\n    pass\n",
    ));
    assert_eq!(call, [(19, past.clone()), (23, past.clone())]);
    // A supertrait's binding that the implementation must match, after
    // the supertrait's proof.
    let sup = errors_of(&projection_chain(
        "trait Sub < Walk[Out = i32]:\n    fn m(&self) -> i32\n\nimpl Sub for $S:\n    fn m(&self) -> i32:\n        0\n",
    ));
    assert_eq!(sup, [(22, proof(&s70))]);
    // A bound whose trait argument projects from the first: the first
    // bound's proof, and no blame on the second.
    let goal = errors_of(&projection_chain(
        "trait Layer[X]:\n    fn m(&self) -> i32\n\nfn f[I < Walk, O < Layer[I::Out]](i: I, o: O) -> i32:\n    0\n\nfn g(i: $S, o: i32) -> i32:\n    f(i, o)\n",
    ));
    assert_eq!(goal, [(26, proof(&s70))]);
    // A call's result projected from the type whose proof failed is no
    // type to compare.
    let s64 = cut(depth);
    let result = errors_of(&projection_chain(
        "fn g[U < Walk](u: U) -> U::Out:\n    panic(\"\")\n\nfn h(x: $64) -> i32:\n    g(x)\n",
    ));
    assert_eq!(result, [(23, proof(&s64))]);
}

// Driver: #1846, a diagnostic's line and column come from one line index
// per file, built on first use, so locating d diagnostics in a file of n
// bytes costs n + d log n, not n · d. Review F13: one file with 16,000
// syntax errors took 13.6 s.
/// `n` functions whose result has the wrong type: an error each.
fn wrong_results(n: usize) -> String {
    let mut s = String::new();
    for i in 0..n {
        let _ = writeln!(s, "fn f{i}() -> i32: \"a\"");
    }
    s
}

#[test]
fn locating_many_diagnostics_indexes_their_file_once() {
    for n in [2000, 20_000] {
        let source = wrong_results(n);
        let out = compile(&source, &Goal::Analyze);
        let (located, indexed) = hd_driver::count_indexed_bytes(|| out.render_located());
        assert_eq!(indexed, source.len() as u64, "{n} errors");
        let mismatches: Vec<&str> = located
            .lines()
            .filter(|l| l.contains("type-mismatch"))
            .collect();
        assert_eq!(mismatches.len(), n);
        let last = format!("main.hd:{n}:");
        assert!(
            mismatches.last().is_some_and(|l| l.contains(&last)),
            "{:?}",
            mismatches.last()
        );
    }
}

// Checker: #1850, a `@track_caller` call site's record locates the call
// and each argument through its file's one line index, however many
// tracked calls the file holds.
/// One body of `n` tracked calls, one per line, whose callee reads the
/// argument texts.
fn tracked_calls(n: usize) -> String {
    let mut s = String::from(
        "use std.meta.Location\n\n@track_caller\nfn at(x: i32) -> i32:\n    if Location::caller_args().is_empty(): 0 else: x\n\npub fn run() -> i32:\n    let s = 0\n",
    );
    for _ in 0..n {
        s.push_str("    s = at(s + 1)\n");
    }
    s.push_str("    s\n");
    s
}

#[test]
fn tracked_call_records_index_their_file_once() {
    for n in [2000, 20_000] {
        let source = tracked_calls(n);
        let (out, indexed) = hd_driver::count_indexed_bytes(|| compile(&source, &Goal::Analyze));
        assert!(out.diags.is_empty(), "{}", out.render());
        assert_eq!(indexed, source.len() as u64, "{n} tracked calls");
    }
}

/// Builds and runs the literal decision chain on a test thread's 2 MiB
/// stack. 10,000 arms there leave under 210 bytes per arm, so a native
/// call per arm overflows; 50,000 arms on a 32 MiB worker stack left 670
/// and took 4x longer. Control continuation counts include target lookup
/// and branch compaction.
fn emitted_literal_decisions(generate: fn(usize) -> String, strings: bool) {
    std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(move || {
            let program = |n: usize| {
                let mut source = generate(n);
                let argument = if strings {
                    format!("\"k{}\"", n / 2)
                } else {
                    (n / 2).to_string()
                };
                let _ = write!(
                    source,
                    "\npub fn main() -> void $ Console:\n    println(run({argument}))\n"
                );
                source
            };
            let goal = Goal::Program {
                entry: "main".into(),
            };
            // CI builds the compiler with --release. Force the verifier
            // there too: its recursive Balance walk was the #2775 cause.
            let packages = Packages {
                verify_own: true,
                ..Packages::default()
            };
            let compile = |source: &str| compile_with(source, &goal, &packages);
            let initial = compile(&program(1));
            assert!(!initial.diags.has_errors(), "{}", initial.render());
            let mut base = 0;
            let sizes: &[usize] = if strings {
                &[1000, 10_000]
            } else {
                &[1000, 10_000, 100_000]
            };
            for &n in sizes {
                let (out, work) = hd_wasm::work::count_emission(|| compile(&program(n)));
                assert!(!out.diags.has_errors(), "size {n}: {}", out.render());
                let wasm = out.wasm.as_deref().expect("the program links");
                let ran = crate::release_profile_run::run_wasm(
                    if strings {
                        "deep-string-match"
                    } else {
                        "deep-integer-match"
                    },
                    wasm,
                );
                assert!(
                    ran.status.success(),
                    "size {n}: {}",
                    String::from_utf8_lossy(&ran.stderr)
                );
                assert_eq!(
                    String::from_utf8_lossy(&ran.stdout),
                    format!("{}\n", (n / 2) % 7)
                );
                assert!(
                    ran.stderr.is_empty(),
                    "{}",
                    String::from_utf8_lossy(&ran.stderr)
                );
                if n == 1000 {
                    base = work;
                }
                assert!(
                    base > 0 && work <= (n / 1000) as u64 * base * 5 / 4,
                    "control work for 1000 and {n} arms: {base}, {work}"
                );
            }
        })
        .expect("worker-stack thread")
        .join()
        .expect("build and run without overflowing a test thread's stack");
}

#[test]
fn literal_match_builds_and_runs_ten_thousand_arms_on_a_small_stack() {
    emitted_literal_decisions(literal_match, false);
}

// Both source forms must reuse one length comparison and the two
// overlapping word loads for every five-byte key (#3386).
#[test]
fn string_decisions_share_loads_across_short_keys() -> Result<(), Box<dyn std::error::Error>> {
    use hd_base::SliceSort as _;
    use wasmparser::{Operator, Parser, Payload};
    let mut previous = 0;
    for n in [4, 16] {
        let mut early = String::new();
        let mut cases = String::new();
        for k in 0..n {
            write!(early, include_str!("programs/wide_chain/text_if.hd"), k)?;
            write!(cases, include_str!("programs/wide_chain/text_arm.hd"), k)?;
        }
        let source = include_str!("programs/wide_chain/text.hd")
            .replace("@EARLY@\n", &early)
            .replace("@CASES@\n", &cases)
            .replace("@LAST@", &format!("key{:02}", n - 1));
        let (out, work) = hd_wasm::work::count_emission(|| {
            compile_with(
                &source,
                &Goal::Program {
                    entry: "main".into(),
                },
                &Packages {
                    level: hd_driver::OptLevel::Optimized,
                    build_profile: hd_driver::BuildProfile::Release,
                    instruction_origins: true,
                    ..Packages::default()
                },
            )
        });
        assert!(
            work > 0 && (previous == 0 || work <= 4 * previous),
            "{previous} -> {work}"
        );
        previous = work;
        assert!(!out.diags.has_errors(), "{}", out.render());
        let wasm = out.wasm.as_deref().ok_or("missing module")?;
        let mut linked = out.instruction_origins;
        linked.sort_stable_by_key(|f| f.index);
        let mut functions = linked.iter();
        let mut checked = 0;
        for payload in Parser::new(0).parse_all(wasm) {
            let Payload::CodeSectionEntry(body) = payload? else {
                continue;
            };
            let f = functions.next().ok_or("missing link record")?;
            if !matches!(f.name.as_str(), "app/main/early#0" | "app/main/decide#0") {
                continue;
            }
            let (mut loads, mut selects) = (0usize, 0usize);
            for op in body.get_operators_reader()? {
                let op = op?;
                loads += usize::from(matches!(op, Operator::I32Load { .. }));
                selects += usize::from(matches!(op, Operator::Select));
            }
            assert_eq!((loads, selects), (2, 1), "{} at width {n}", f.name);
            checked += 1;
        }
        assert_eq!(checked, 2);
        let ran = hd_testkit::stages::node_host::run(wasm, &[], std::time::Duration::from_secs(5))?;
        assert_eq!(ran.exit, 0, "{ran:?}");
        let last = n - 1;
        assert_eq!(
            ran.stdout,
            format!("0\n0\n{last}\n{last}\n-1\n-1\n-1\n-1\n-1\n-1\n").as_bytes()
        );
    }
    Ok(())
}

/// The entries of each `br_table` in `wasm`.
fn br_table_sizes(wasm: &[u8]) -> Vec<u32> {
    let mut sizes = Vec::new();
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        if let Ok(wasmparser::Payload::CodeSectionEntry(body)) = payload {
            let mut ops = body.get_operators_reader().expect("operators");
            while !ops.eof() {
                if let Ok(wasmparser::Operator::BrTable { targets }) = ops.read() {
                    sizes.push(targets.len());
                }
            }
        }
    }
    sizes
}

// Emitter: #2912, a `br_table` holds at most V8's 65,520 entries. A
// dense chain of that many cases is one table; one case more is two,
// tried in turn, and every value takes its own case through both.
#[test]
fn an_equality_chain_wider_than_a_br_table_splits_into_tables() {
    const MAX: i64 = 65_520;
    for n in [MAX, MAX + 1] {
        let mut source = String::from(include_str!("programs/wide_chain/main.hd"));
        for k in 0..n {
            let _ = writeln!(source, "        {} => {}", k - 5, k % 7);
        }
        let _ = writeln!(source, "        _ => {}\n", -1);
        source.push_str(&literal_match(usize::try_from(n).expect("a size")));
        let out = compile_with(
            &source,
            &Goal::Program {
                entry: "main".into(),
            },
            &Packages::default(),
        );
        assert!(!out.diags.has_errors(), "size {n}: {}", out.render());
        let wasm = out.wasm.as_deref().expect("the program links");
        let sizes = br_table_sizes(wasm);
        assert!(
            sizes.iter().all(|&s| i64::from(s) <= MAX),
            "size {n}: {sizes:?}"
        );
        let full = sizes.iter().filter(|&&s| i64::from(s) == MAX).count();
        assert_eq!(full, 2, "size {n}: one full table per function");
        let ran = crate::release_profile_run::run_wasm("wide-integer-chain", wasm);
        assert!(
            ran.status.success(),
            "size {n}: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
        // `run`'s default is `n`, `wide`'s is -1.
        let mut want = String::new();
        for a in [-1, 0, MAX - 1, MAX, MAX + 1] {
            let (r, w) = if (0..n).contains(&a) {
                (a % 7, a % 7)
            } else {
                (n, -1)
            };
            let _ = writeln!(want, "{r} {w}");
        }
        assert_eq!(String::from_utf8_lossy(&ran.stdout), want, "size {n}");
    }
}

/// `programs/wide_enum/main.hd` with its enum's `n` variants, an arm for
/// each in both matches, and the last variant for `LAST`: arm `Vk` gives
/// `k ^ 1`, with a live parameter for V1 so constant-match folding
/// cannot replace runtime dispatch.
fn wide_enum(n: u32) -> String {
    let (mut direct, mut optional, mut variants) = (String::new(), String::new(), String::new());
    for k in 0..n {
        let value = if k == 1 {
            "seed".to_owned()
        } else {
            (k ^ 1).to_string()
        };
        let _ = writeln!(direct, "        .V{k} => {value}");
        let _ = writeln!(optional, "        .Some(.V{k}) => {value}");
        let _ = writeln!(variants, "    V{k}");
    }
    include_str!("programs/wide_enum/main.hd")
        .replace("        # direct arms\n", &direct)
        .replace("        # optional arms\n", &optional)
        .replace("    # variants\n", &variants)
        .replace("Wide.LAST", &format!("Wide.V{}", n - 1))
}

// Emitter: #3036, an enum match's `br_table` holds at most V8's 65,520
// entries too. At 65,521 variants the tag's table is full, its last
// variant the default, and `Wide?`'s cell, one value more, is two
// windows; one variant more makes the tag's two windows as well. The
// first variant, both sides of the edge and the last each take their own
// arm on V8. Writing the tables is linear in the variants: a quadratic
// emitter would be thousands of times the bound.
#[test]
fn an_enum_match_wider_than_a_br_table_splits_into_tables() {
    const MAX: u32 = 65_520;
    for n in [MAX + 1, MAX + 2] {
        let source = wide_enum(n);
        let (out, work) = hd_wasm::work::count_emission(|| {
            compile(
                &source,
                &Goal::Program {
                    entry: "main".into(),
                },
            )
        });
        assert!(!out.diags.has_errors(), "{n} variants: {}", out.render());
        let wasm = out.wasm.as_deref().expect("the program links");
        let sizes = br_table_sizes(wasm);
        assert!(sizes.iter().all(|&s| s <= MAX), "{n} variants: {sizes:?}");
        let full = sizes.iter().filter(|&&s| s == MAX).count();
        assert_eq!(full, 2, "{n} variants: one full table per match, {sizes:?}");
        assert!(
            (u64::from(n)..=64 * u64::from(n)).contains(&work),
            "switch work for {n} variants: {work}"
        );
        let ran = crate::release_profile_run::run_wasm("wide-enum-match", wasm);
        assert!(
            ran.status.success(),
            "{n} variants: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
        let mut want = String::new();
        for k in [0, 1, MAX - 1, MAX, n - 1] {
            let _ = writeln!(want, "{} {}", k ^ 1, k ^ 1);
        }
        want.push_str("-1\n");
        assert_eq!(String::from_utf8_lossy(&ran.stdout), want, "{n} variants");
    }
}

#[test]
fn string_match_builds_and_runs_ten_thousand_arms_on_a_small_stack() {
    emitted_literal_decisions(string_match, true);
}

/// A proof that `Box[Box[...[i32]...]]`, `depth` deep, implements a
/// trait implemented for `Box[T]` given `T`'s proof.
fn deep_proof(depth: usize) -> String {
    format!(
        "trait Marker\nstruct Box[T]:\n    value: T\nimpl Marker for i32\nimpl[T < Marker] Marker for Box[T]\nfn need[T < Marker](value: T) -> void:\n    pass\nfn deep(value: {}i32{}) -> void:\n    need(value)\n",
        "Box[".repeat(depth),
        "]".repeat(depth)
    )
}

/// The one diagnostic of `source`, which has `code`.
fn only_message(source: &str, code: &str) -> String {
    let out = compile(source, &Goal::Analyze);
    let codes: Vec<&str> = out.diags.code.iter().map(|c| c.as_str()).collect();
    assert_eq!(codes, [code], "{}", out.render());
    out.diags.get_text(out.diags.message[0]).to_owned()
}

/// Bytes a message naming two cut types stays under.
const SHORT_MESSAGE: usize = 2 * hd_iface::iface::SHOWN_TYPE_BYTES + 80;

#[test]
fn a_mismatch_on_a_doubled_tuple_prints_a_short_type() {
    // 22 levels expand to 4 million strings, 29 MB uncut.
    for levels in [18, 22] {
        let message = only_message(&doubled_tuple(levels), "type-mismatch");
        assert!(
            message.len() <= SHORT_MESSAGE && message.contains("found ((((((((..., ...)"),
            "{levels} levels: {} bytes: {message}",
            message.len()
        );
    }
}

#[test]
fn a_proof_past_the_depth_limit_prints_a_short_type() {
    for depth in [70, 150] {
        let message = only_message(&deep_proof(depth), "trait-resolution-depth");
        assert!(
            message.len() <= SHORT_MESSAGE
                && message.contains("Box[Box[Box[Box[Box[Box[Box[Box[...]]]]]]]]"),
            "depth {depth}: {} bytes: {message}",
            message.len()
        );
    }
}

/// A generated program of a size.
type Generator = fn(usize) -> String;

/// `n` functions, each declaring a local struct `P` and an inherent local
/// impl of it, and calling its method: `n` locals of one name, and `n`
/// local impls each seen by one body.
fn local_types(n: usize) -> String {
    let mut out = String::from("pub fn main() -> void: pass\n");
    for i in 0..n {
        let _ = write!(
            out,
            "fn g{i}() -> i32:\n    struct P:\n        a: i32\n        b: i32\n    impl P:\n        fn get{i}(self) -> i32: self.a\n    p := P {{ a: +1, b: +2 }}\n    p.get{i}()\n"
        );
    }
    out
}

// Resolver and checker: #1878, a local type or impl is found through the
// module's index of locals, by name and byte, not by a filter over every
// local of the module per use; and a body's local impls in scope change
// only where one starts or ends, not by a list of the unseen ones per
// statement.
#[test]
fn local_declarations_are_found_by_one_probe_each() {
    on_small_stack(|| {
        let mut base = 0;
        for n in [200, 3_200] {
            let (out, probes) =
                hd_iface::work::count_local_probes(|| compile(&local_types(n), &Goal::Analyze));
            assert!(out.diags.is_empty(), "{n}: {}", out.render());
            if n == 200 {
                base = probes;
            }
            assert!(
                base > 0 && probes <= 16 * base * 5 / 4,
                "local lookups for 200 and {n} functions: {base}, {probes}"
            );
        }
    });
}

/// `n` named constants, each the one before it plus 0, and a const
/// argument that names the last.
fn const_chain(n: usize) -> String {
    let mut s = String::from("struct Wide[N < const u64]:\n    v: i32\n\nc0 := 1\n");
    for i in 1..n {
        let _ = writeln!(s, "c{i} := c{} + 0", i - 1);
    }
    let _ = write!(
        s,
        "\nfn f(a: &Wide[c{}]) -> i32: a.v\n\npub fn main() -> void: pass\n",
        n - 1
    );
    s
}

// Const evaluation is a stack machine that keeps what it read of a
// module's named constants: a chain of n reads each once, for its own
// initializer and for a const argument's type, and recurses on none.
#[test]
fn a_chain_of_named_constants_is_read_once_each_on_a_small_stack() {
    on_small_stack(|| {
        let mut base = 0;
        for n in [1_000, 10_000] {
            let (out, nodes) =
                hd_iface::work::count_const_nodes(|| compile(&const_chain(n), &Goal::Analyze));
            assert!(out.diags.is_empty(), "{n}: {}", out.render());
            if n == 1_000 {
                base = nodes;
            }
            assert!(
                base > 0 && nodes <= 10 * base + 100,
                "const nodes for 1,000 and {n} constants: {base}, {nodes}"
            );
        }
    });
}

/// A local function inside a function of 1,024 type parameters, whose
/// parameter names an unknown type, and whose body names `n` unknown const
/// arguments: the uses scale, as a function has at most 32 parameters
/// (`fn.limit.parameters`).
fn local_fn_unknown_types(n: usize) -> String {
    let list: Vec<String> = (0..1024).map(|i| format!("T{i}")).collect();
    let mut s = format!(
        "struct Fixed[N < const i32]:\n    v: i32\n\nfn outer[{}]() -> i32:\n    fn inner(p: U) -> i32:\n",
        list.join(", "),
    );
    for i in 0..n {
        let _ = writeln!(s, "        let f{i}: Fixed[C{i}] = Fixed {{ v: +1 }}");
    }
    s.push_str("        +1\n    +1\n");
    s
}

// Checker: #1877, a name that reaches nothing asks the module's index of
// enclosing parameters, built once, with one probe: a walk down from the
// root scanning each level's children, then a compare with each of the
// 1,024 enclosing parameters, cost that per use.
#[test]
fn unknown_names_in_a_local_function_ask_the_enclosing_index_once_each() {
    on_test_stack(|| {
        for n in [1_000, 10_000] {
            let (out, work) = hd_iface::work::count_enclosing_work(|| {
                compile(&local_fn_unknown_types(n), &Goal::Analyze)
            });
            let unknown = out
                .diags
                .code
                .iter()
                .filter(|c| matches!(c.as_str(), "unknown-type" | "unknown-name"))
                .count();
            assert!(unknown >= n, "{n}: {}", out.render());
            // The 1,025 names indexed once (`Self` of none, `T0`..`T1023`,
            // `N`), then a few questions per use (5 measured).
            assert!(
                work <= 1_100 + 6 * n as u64,
                "enclosing work for {n} uses: {work}"
            );
        }
    });
}

/// A struct whose `n` fields each name an unknown type, every other one a
/// name std exports (`StringBuilder`), so each asks for an import hint.
fn unknown_field_types(n: usize) -> String {
    let mut s = String::from("pub fn main() -> void: pass\n\nstruct Wide:\n");
    for i in 0..n {
        if i % 2 == 0 {
            let _ = writeln!(s, "    f{i}: Unknown{i}");
        } else {
            let _ = writeln!(s, "    f{i}: StringBuilder");
        }
    }
    s
}

// Resolver and checker: #1876, an unknown name's import hint asks the
// explicit std index by name, built once, with one probe:
// a pass over every export of std per unknown name cost about 175 µs each.
#[test]
fn import_hints_probe_one_explicit_index() {
    on_test_stack(|| {
        for n in [1_000, 10_000] {
            let (out, work) = hd_iface::work::count_hint_work(|| {
                compile(&unknown_field_types(n), &Goal::Analyze)
            });
            let shown = out.render();
            let hinted = shown.matches("; add `use std.text.StringBuilder`").count();
            assert_eq!(hinted, n / 2, "{n}: {shown}");
            // The explicit std exports are indexed once, followed by a
            // few probes per unknown name (4.5 measured): not std's
            // exports per name.
            assert!(
                work <= 600 + 5 * n as u64,
                "hint work for {n} unknown names: {work}"
            );
        }
    });
}

// #1876: the index answers for a module's last segment too: an unknown
// `json` is std's module, `min` has one home, and `max` has several.
#[test]
fn import_hints_name_a_module_and_several_homes_from_the_index() {
    let out = compile(
        "pub fn main() -> void:\n    a := json\n    b := min\n    c := max\n",
        &Goal::Analyze,
    );
    let shown = out.render();
    assert!(
        shown.contains("`json` is not defined; add `use std.encoding.json`"),
        "{shown}"
    );
    assert!(
        shown.contains("`min` is not defined; add `use std.cmp.min`"),
        "{shown}"
    );
    assert!(
        shown.contains("`max` has several public std homes: `std.cmp`, `std.validate`"),
        "{shown}"
    );
}

/// `n` traits, each with an implementation, a newtype and a struct that
/// derive `Eq`, and a struct with a block with no trait that derives
/// `Debug`: `3n` derivations, each finding its template, its heads and
/// its target's block.
fn derived_types(n: usize) -> String {
    let mut s = String::from("use std.meta.Structure\n\n");
    for i in 0..n {
        let _ = write!(
            s,
            "trait T{i}:\n    fn f(self) -> i32\n\nstruct S{i}:\n    a: i32\n\nimpl T{i} for S{i}:\n    fn f(self) -> i32: self.a\n\n@derive(Eq)\ntype M{i}(i32)\n\n@derive(Eq)\nstruct D{i}:\n    a: i32\n\n@derive(Debug)\nstruct B{i}:\n    a: i32\n\nimpl B{i} by Structure:\n    a = []\n\n"
        );
    }
    s
}

// Derivations: #1928, a derivation finds its trait's template through an
// index of the templates by trait, its type's heads and its block with no
// trait through the module's index by item, and a newtype its derived
// impls through an index by target, one probe each, not a scan of every
// item or head per derivation.
#[test]
fn derivations_find_what_they_need_by_one_probe_each() {
    on_small_stack(|| {
        let mut base = 0;
        for n in [100, 1_000] {
            let (out, work) =
                hd_iface::work::count_derive_work(|| compile(&derived_types(n), &Goal::Analyze));
            assert!(out.diags.is_empty(), "{n}: {}", out.render());
            if n == 100 {
                base = work;
            }
            assert!(
                base > 0 && work <= 10 * base * 5 / 4,
                "derivation lookups for 100 and {n}: {base}, {work}"
            );
        }
    });
}

/// A body binding `p0 := (+1, +2)`, then `p{i} := (p{i-1}, p{i-1})` for
/// `n` levels (a type of 2^n leaves and n distinct nodes, while its
/// literals are open), or `x0 := ["a"]`, then `x{i} := [x{i-1}]`.
fn doubled_types(doubled: bool, n: usize) -> String {
    let mut s = String::from("pub fn main() -> void:\n");
    if doubled {
        s.push_str("    p0 := (+1, +2)\n");
        for i in 1..=n {
            let _ = writeln!(s, "    p{i} := (p{}, p{})", i - 1, i - 1);
        }
        let _ = writeln!(s, "    _ := p{n}");
    } else {
        s.push_str("    x0 := [\"a\"]\n");
        for i in 1..=n {
            let _ = writeln!(s, "    x{i} := [x{}]", i - 1);
        }
        let _ = writeln!(s, "    _ := x{n}");
    }
    s
}

// Types: #1891, resolving variables, the occurs check and the solver's
// folds walk each distinct node of an interned type once (memoized by
// type id), not the type as a tree. A use resolves only the head, or
// nothing when no projection, opaque type or poison is reachable through
// a binding; a closed resolution is kept across calls until a rollback or
// `rebind` undoes a binding under it, so writeback and the occurs check
// resolve each node once per body. Both a chain of list types and a
// doubled tuple whose literals stay open until writeback cost work
// linear in their depth (the tuple's grew as its square, before that as
// 2^depth).
#[test]
fn type_walks_visit_each_distinct_node_once() {
    on_test_stack(|| {
        for (doubled, small) in [(false, 90), (true, 40)] {
            let mut base = 0;
            for n in [small, small * 10] {
                let (out, nodes) = hd_types::work::count_type_nodes(|| {
                    compile(&doubled_types(doubled, n), &Goal::Analyze)
                });
                assert!(out.diags.is_empty(), "{doubled} {n}: {}", out.render());
                if n == small {
                    base = nodes;
                }
                assert!(
                    base > 0 && nodes <= 10 * base * 5 / 4,
                    "type nodes walked for {small} and {n} levels ({doubled}): {base}, {nodes}"
                );
            }
        }
    });
}

/// A doubled tuple `n` levels deep passed on: through a generic call
/// (`id(x{n})`), or through an alias chain `type A{i} = (A{i-1}, A{i-1})`.
/// Or a pair of `Two[...Two[S::Item]]` (`n` deep), each node holding a
/// projection, both halves one type, passed on from a parameter; or the
/// same pair over a type parameter `T` (`param`).
fn passed_doubled(shape: &str, n: usize) -> String {
    let mut s = String::new();
    match shape {
        "generic" => s.push_str("fn id[T](v: T) -> T: v\n"),
        "alias" => {
            s.push_str("type A0 = string\n");
            for i in 1..=n {
                let _ = writeln!(s, "type A{i} = (A{}, A{})", i - 1, i - 1);
            }
            let _ = writeln!(s, "fn id(v: A{n}) -> A{n}: v");
        }
        _ => {
            s.push_str(
                "trait Source:\n    type Item\n\nstruct P: pass\n\n\
                 impl Source for P:\n    type Item = string\n\n\
                 struct Two[T]:\n    a: T\n    b: T\n\n",
            );
            // `param`: the chain holds a parameter itself, not only in a
            // projection, so each level leaves it for the environment.
            let param = shape == "param";
            let bottom = if param { "T" } else { "S::Item" };
            let (mut w, mut v) = (String::from(bottom), String::from("string"));
            for _ in 0..n {
                w = format!("Two[{w}]");
                v = format!("Two[{v}]");
            }
            if param {
                let _ = writeln!(s, "fn id[T](v: ({w}, {w})) -> ({w}, {w}): v");
                let _ = writeln!(s, "fn pass_on(v: ({v}, {v})) -> void:\n    _ := id(v)");
            } else {
                let _ = writeln!(s, "fn id[S < Source](s: S, v: ({w}, {w})) -> ({w}, {w}): v");
                let _ = writeln!(
                    s,
                    "fn pass_on(v: ({v}, {v})) -> void:\n    _ := id(P {{}}, v)"
                );
            }
            return s;
        }
    }
    s.push_str("pub fn main() -> void:\n    x0 := \"a\"\n");
    for i in 1..=n {
        let _ = writeln!(s, "    x{i} := (x{}, x{})", i - 1, i - 1);
    }
    let _ = writeln!(s, "    _ := id(x{n})");
    s
}

// Checker: #1886, passing a shared type on walks each distinct node once.
// The occurs check behind a generic call's binding is the worklist of
// #1891 (5cde4114c). This commit makes the rest walk each distinct node
// once, by type id: `Ck::normalize_deep` returns a type with no
// projection as it is and memoizes the rest; `Types::subst`, the copy
// row's `copy_parts` and the instantiation-cycle check's `params_in` keep
// the nodes they did. Before, each followed the type as a tree: 2^n nodes
// for n levels (the generic call at 60 levels over 60 s).
#[test]
fn passing_a_doubled_type_on_walks_each_node_once() {
    on_test_stack(|| {
        for shape in ["generic", "alias"] {
            let mut base = 0;
            for n in [20, 200] {
                let (out, nodes) = hd_types::work::count_type_nodes(|| {
                    compile(&passed_doubled(shape, n), &Goal::Analyze)
                });
                assert!(out.diags.is_empty(), "{shape} {n}: {}", out.render());
                if n == 20 {
                    base = nodes;
                }
                // The alias chain holds no variable and no projection, so
                // no counted walk enters it: `normalize_deep` returns it at
                // its gate, where it once rebuilt 2^n nodes.
                assert!(
                    (base > 0 || shape == "alias") && nodes <= 10 * base * 5 / 4,
                    "type nodes walked for 20 and {n} levels ({shape}): {base}, {nodes}"
                );
            }
        }
    });
}

// Types: #1985, the `Copy` row is asked at each level of a `Two` chain from
// the top down. Each walk keeps every node's answer it knows (nothing
// left, or the one list its parts leave), so the levels below hit the
// memo. A projection in every node also makes `normalize_deep` take the
// shared half from its memo and `subst` overflow its array into the map.
#[test]
fn copy_goals_down_a_generic_chain_walk_each_level_once() {
    on_test_stack(|| {
        // The first build of a process also checks what the std needs;
        // count only the chains.
        let _ = compile(&passed_doubled("projection", 2), &Goal::Analyze);
        for shape in ["projection", "param"] {
            let mut base = 0;
            for n in [10, 100] {
                let (out, nodes) = hd_types::work::count_type_nodes(|| {
                    compile(&passed_doubled(shape, n), &Goal::Analyze)
                });
                assert!(out.diags.is_empty(), "{shape} {n}: {}", out.render());
                if n == 10 {
                    base = nodes;
                }
                assert!(
                    base > 0 && nodes <= 10 * base * 5 / 4,
                    "type nodes walked for 10 and {n} levels ({shape}): {base}, {nodes}"
                );
            }
        }
    });
}

/// A value of `Two` doubled `n` levels deep, passed to a `Wire` bound or
/// to a library marker's (`module.marker.structural`).
fn marker_doubled(library: bool, n: usize) -> String {
    let mut s = String::from(
        "use std.meta.{Marker, Wire}\n\npub trait Gpu < Marker\n\nimpl Gpu for string\n\nstruct Two[T]:\n    a: T\n    b: T\n\nfn post[T < Wire](v: T) -> void: pass\n\nfn launch[T < Gpu](v: T) -> void: pass\n\npub fn main() -> void:\n    x0 := \"a\"\n",
    );
    for i in 1..=n {
        let _ = writeln!(s, "    x{i} := Two {{ a: x{}, b: x{} }}", i - 1, i - 1);
    }
    let _ = writeln!(s, "    {}(x{n})", if library { "launch" } else { "post" });
    s
}

// Types: a marker goal walks each distinct node of the asked type once, as
// the `Copy` row does (#1886): `Two` doubled n levels is 2^n leaves.
#[test]
fn marker_goals_walk_each_distinct_node_once() {
    on_test_stack(|| {
        let _ = compile(&marker_doubled(false, 2), &Goal::Analyze);
        for library in [false, true] {
            let mut base = 0;
            for n in [10, 100] {
                let (out, nodes) = hd_types::work::count_type_nodes(|| {
                    compile(&marker_doubled(library, n), &Goal::Analyze)
                });
                assert!(out.diags.is_empty(), "{library} {n}: {}", out.render());
                if n == 10 {
                    base = nodes;
                }
                assert!(
                    base > 0 && nodes <= 10 * base * 5 / 4,
                    "type nodes walked for 10 and {n} levels (library {library}): {base}, {nodes}"
                );
            }
        }
    });
}

/// A ring of `depth` enums, each with `width` variants that hold the next
/// enum at a different wrapper of `T` (`module.marker.structural`, #2512),
/// asked `Send` at `i32`, or at `*Point`, which its `Leaf` reaches.
fn marker_growth(width: usize, depth: usize, bad: bool) -> String {
    let mut s = String::from("use std.meta.Send\n\nstruct Point:\n    x: i32\n\n");
    for k in 0..width {
        let _ = writeln!(s, "struct W{k}[T]:\n    v: T\n");
    }
    for i in 0..depth {
        let _ = writeln!(s, "enum G{i}[T]:\n    Done\n    Leaf(T)");
        for k in 0..width {
            let _ = writeln!(s, "    V{k}(List[G{}[W{k}[T]]])", (i + 1) % depth);
        }
        s.push('\n');
    }
    let arg = if bad { "*Point" } else { "i32" };
    let _ = writeln!(
        s,
        "fn check_send[T < Send](value: T) -> void:\n    pass\n\nfn demo(g: G0[{arg}]) -> void:\n    check_send(g)"
    );
    s
}

// Types: #2512, a marker judges each declaration once with its parameters
// abstract. Each step of the ring makes `width` new, deeper instances, so
// a walk at the instance never ends; the declarations' conditions are
// `depth` nodes of `width` parts each, and the work grows with the text.
#[test]
fn marker_goals_over_growing_families_judge_each_declaration_once() {
    on_test_stack(|| {
        let _ = compile(&marker_growth(2, 2, false), &Goal::Analyze);
        for bad in [false, true] {
            let mut base = 0;
            for width in [100, 1000] {
                let (out, nodes) = hd_types::work::count_type_nodes(|| {
                    compile(&marker_growth(width, 20, bad), &Goal::Analyze)
                });
                let codes: Vec<&str> = out.diags.code.iter().map(|c| c.as_str()).collect();
                let want: &[&str] = if bad {
                    &["unsatisfied-trait-bound"]
                } else {
                    &[]
                };
                assert_eq!(codes, want, "{width} {bad}: {}", out.render());
                if width == 100 {
                    base = nodes;
                }
                assert!(
                    base > 0 && nodes <= 10 * base * 5 / 4,
                    "type nodes for widths 100 and {width} (bad {bad}): {base}, {nodes}"
                );
            }
        }
    });
}

// Checker and emitter: #1926, a struct's fields are found by name in one
// index per struct, a type's copy answer is walked once per pass and per
// run, and a field read takes its place from one layout per struct: each
// read walked or laid out every field of the struct.
#[test]
fn wide_struct_reads_cost_one_probe_per_field() {
    on_test_stack(|| {
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let build = |n: usize| {
            let (out, work) =
                hd_layout::work::count_member_layouts(|| compile(&wide_struct(n), &goal));
            assert!(!out.diags.has_errors(), "{n}: {}", out.render());
            work
        };
        let (small, large) = (build(200), build(2_000));
        // The struct laid out once, then one probe per field read.
        assert!(
            small > 0 && large <= 10 * small + 100,
            "member layouts for 200 and 2,000 fields: {small} and {large}"
        );
    });
}

/// One enum with `n` payload variants, each read by a match arm (#1909).
fn enum_payload_arms(n: usize) -> String {
    let mut s = String::from("enum Big:\n    Zero\n");
    for i in 0..n {
        let _ = writeln!(s, "    V{i}(x: i32)");
    }
    s.push_str("\nfn weigh(b: Big) -> i32:\n    match b:\n        .Zero => +0\n");
    for i in 0..n {
        let _ = writeln!(s, "        .V{i}(x) => x + 1");
    }
    s.push_str("\npub fn main() -> void $ Console:\n    println(weigh(Big.Zero))\n");
    s
}

#[test]
fn enum_arm_payload_layout_work_is_linear() {
    on_test_stack(|| {
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let build = |n| {
            let (out, work) =
                hd_layout::work::count_member_layouts(|| compile(&enum_payload_arms(n), &goal));
            assert!(!out.diags.has_errors(), "{n}: {}", out.render());
            work
        };
        let (small, large) = (build(100), build(1_000));
        eprintln!("enum payload layout work for 100 and 1,000 arms: {small} and {large}");
        assert!(
            small > 0 && large <= 10 * small + 100,
            "enum payload layout work for 100 and 1,000 arms: {small} and {large}"
        );
    });
}

/// One string of `n` interpolations of one local, its length read back:
/// the scale check's `interpolation` shape (#1914).
fn interpolated_local(n: usize) -> String {
    format!(
        "pub fn main() -> void $ Console:\n    let t = +0\n    s := \"start{}\"\n    t = i32(s.len())\n    println(\"$t\")\n",
        " $t".repeat(n)
    )
}

/// `n` values, then an else-if chain of `n` arms whose last arm reads all
/// of them: each value is live past every arm but not in it, so a range
/// per local with a hole per arm it skips would be `n²` pieces.
fn else_if_reads_past_arms(n: usize) -> String {
    let mut s = String::from("fn pick(k: i32) -> i32:\n");
    for i in 0..n {
        let _ = writeln!(s, "    v{i} := k * {i} + 1");
    }
    for i in 0..n {
        let head = if i == 0 { "if" } else { "else if" };
        let _ = writeln!(s, "    {head} k == {i}:\n        k + {i}");
    }
    let sum: Vec<String> = (0..n).map(|i| format!("v{i}")).collect();
    let _ = writeln!(s, "    else:\n        {}", sum.join(" + "));
    s.push_str("\npub fn main() -> void $ Console:\n    r := pick(+7)\n    println(\"$r\")\n");
    s
}

// Emitter: #1935 and #1914, the backend's liveness keeps each block's live
// set as a persistent set that shares what the block leaves alone, and
// local coalescing is a linear scan over live ranges with holes: each block
// kept its own copy of every live local, and coalescing built a locals by
// locals conflict matrix, so `n` values live across `n` blocks cost `n²`.
#[test]
fn liveness_and_coalescing_work_is_linear_in_live_values() {
    on_test_stack(|| {
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let build = |source: String| {
            let (out, work) = hd_wasm::work::count_emission(|| compile(&source, &goal));
            assert!(!out.diags.has_errors(), "{}", out.render());
            work
        };
        // #1914's smallest size, #1935's largest, and an else-if chain
        // whose `n` arms all skip `n` live values, each with the size 10x
        // from it. A persistent set's insert copies one path of about
        // `log2 n` nodes, so work grows by 10x times the growth of `log2 n`
        // (12.1x, 10.0x and 10.1x measured), within 14x; the quadratic
        // sets grew 100x, and a hole per value per arm passed 8 GB at
        // 2,000 arms.
        for (shape, generate, small) in [
            (
                "interpolation",
                interpolated_local as fn(usize) -> String,
                500,
            ),
            ("wide-struct", wide_struct, 800),
            ("else-if", else_if_reads_past_arms, 200),
        ] {
            // The marker keeps another test's build of the same program,
            // already in the compiler's cache, from answering for this one.
            let marked = |n: usize| generate(n) + "\nfn liveness_only() -> i32:\n    1\n";
            let (a, b) = (build(marked(small)), build(marked(small * 10)));
            assert!(
                a > 0 && b <= a * 14,
                "{shape}: liveness work for {small} and {}: {a} and {b}",
                small * 10
            );
        }
    });
}

/// #1895: keep every trimmed string alive until the final length sum.
fn live_string_temporaries(n: usize) -> String {
    let mut s = String::from("pub fn main() -> void $ Console:\n");
    for i in 0..n {
        let _ = writeln!(s, "    s{i} := \"a{i}\".trim()");
    }
    s.push_str("    total := ");
    for i in 0..n {
        if i != 0 {
            s.push_str(" + ");
        }
        let _ = write!(s, "s{i}.len()");
    }
    s.push_str("\n    println(total)\n");
    s
}

#[test]
fn string_temporary_coalescing_work_is_near_linear() {
    on_test_stack(|| {
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let build = |n| {
            let (out, work) =
                hd_wasm::work::count_emission(|| compile(&live_string_temporaries(n), &goal));
            assert!(!out.diags.has_errors(), "{n}: {}", out.render());
            eprintln!("string temporary liveness/coalescing at {n}: {work}");
            work
        };
        let (a, b, c) = (build(1_000), build(4_000), build(10_000));
        // Persistent live sets add a logarithmic path per local, rather
        // than constructing pairwise interference or a dense row per block.
        assert!(a > 0 && b <= a * 6, "1000/4000: {a}/{b}");
        assert!(c <= a * 14, "1000/10000: {a}/{c}");
    });
}

/// One body of `n` calls, each lending a part of one local to a callee
/// that only reads it: `n` argument promotion sites.
fn promoted_calls(n: usize) -> String {
    let mut s = String::from(
        "use std.meta.inline\n\nstruct Wrap:\n    name: string\n\n@inline(.Never)\nfn label(w: &Wrap) -> usize:\n    w.name.len() + 1\n\npub fn main() -> void $ Console:\n    let w = Wrap { name: \"x\" }\n    let t = +0\n",
    );
    for _ in 0..n {
        s.push_str("    t = t + label(&w)\n");
    }
    s.push_str("    println(\"$t\")\n");
    s
}

// Mono: #1914, argument promotion scanned the whole caller body for each
// call site (`promotable_args`), so `n` calls cost `n²`; the body's
// census is made once now and each argument is one lookup.
#[test]
fn promotion_census_work_is_linear_in_call_sites() {
    on_test_stack(|| {
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let build = |source: String| {
            let ((out, work), outer) = hd_tir::own::promote::count_census(|| {
                hd_tir::own::promote::count_census(|| compile(&source, &goal))
            });
            assert!(!out.diags.has_errors(), "{}", out.render());
            assert_eq!(outer, work, "nested censuses propagate the same work");
            work
        };
        // The census reads each instruction once and each argument is one
        // lookup: 5,102 and 21,302 measured, the std bodies a constant.
        let (a, b) = (build(promoted_calls(200)), build(promoted_calls(2_000)));
        assert!(
            a > 0 && b <= a * 10,
            "census work for 200 and 2,000 calls: {a} and {b}"
        );
    });
}

/// `n` structs, each holding the one before by value, each with a
/// constructor and a getter that reads the part before: #2030's shape.
fn by_value_struct_chain(n: usize) -> String {
    let mut s = String::from(
        "struct T0:\n    v: i32\n\nfn mk0() -> T0: T0 { v: +1 }\nfn get0(t: T0) -> i32: t.v\n",
    );
    for i in 1..n {
        let p = i - 1;
        let _ = write!(
            s,
            "\nstruct T{i}:\n    inner: T{p}\n    v: i32\n\nfn mk{i}() -> T{i}: T{i} {{ inner: mk{p}(), v: +{i} }}\nfn get{i}(t: T{i}) -> i32: get{p}(t.inner) * 3 + 1\n"
        );
    }
    let last = n - 1;
    let _ = write!(
        s,
        "\npub fn main() -> void $ Console:\n    println(\"${{get{last}(mk{last}())}}\")\n"
    );
    s
}

// Driver and wasm: #2030, outside a link the ownership passes share one
// layout cache per run on each thread, so each type of the chain is laid
// out from its parts once per run: each body made a cache of its own and
// laid out every part of the chain it touched again.
#[test]
fn a_by_value_struct_chain_is_laid_out_once_per_run() {
    on_test_stack(|| {
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let build = |n: usize| {
            let (out, work) =
                hd_layout::work::count_layout_parts(|| compile(&by_value_struct_chain(n), &goal));
            assert!(!out.diags.has_errors(), "{n}: {}", out.render());
            work
        };
        let (small, large) = (build(100), build(1_000));
        // Per struct: its layout and walks from its parts, once per
        // query kind, in Collect and in the link.
        assert!(
            small > 0 && large <= 10 * small + 100,
            "layout parts for 100 and 1,000 structs: {small} and {large}"
        );
    });
}

/// A tuple doubled through `n` aliases (`type D1 = (D0, D0)`) over the
/// empty tuple, so its `2^n` parts take no storage, built level by level
/// and passed through a function: a generic one at `D{n}` when `generic`,
/// else a plain one. The source grows linearly in `n`.
fn doubled_through_aliases(n: usize, generic: bool) -> String {
    let mut s = String::from("type D0 = ()\n");
    for i in 1..=n {
        let _ = writeln!(s, "type D{i} = (D{p}, D{p})", p = i - 1);
    }
    s.push_str("\nfn make0() -> D0: ()\n");
    for i in 1..=n {
        let _ = write!(
            s,
            "fn make{i}() -> D{i}:\n    let h = make{p}()\n    (h, h)\n",
            p = i - 1
        );
    }
    if generic {
        s.push_str("\nfn hold[T](x: T) -> T: x\n");
    } else {
        let _ = writeln!(s, "\nfn hold(x: D{n}) -> D{n}: x");
    }
    let _ = write!(
        s,
        "\npub fn main() -> void $ Console:\n    let v = hold(make{n}())\n    let (a, _) = v\n    println(\"held\")\n"
    );
    s
}

// Driver: the ownership passes ask a type's layout through the run's
// memo keyed by type id, each entry made from its parts' entries:
// `holds_ref` and `counted_refs_only` walked every part of a type, so
// depth 24 took 9 s and depth 130 did not end. Collection keeps instance
// arguments under `instantiation-too-deep`'s 32 levels, so the generic
// shape runs at 3 and 30.
#[test]
fn layout_probes_grow_linearly_in_alias_depth() {
    on_test_stack(|| {
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let probes = |n: usize, generic: bool| {
            let (out, probes) = hd_driver::work::count_layout_probes(|| {
                compile(&doubled_through_aliases(n, generic), &goal)
            });
            assert!(!out.diags.has_errors(), "{n}: {}", out.render());
            probes
        };
        for (small, large, generic) in [(13, 130, false), (3, 30, true)] {
            // The first build owns std's bodies, which later builds take
            // from the store; depth 1 is then the probes of the program's
            // other bodies, which the depth adds to.
            probes(2, generic);
            let base = probes(1, generic);
            let (a, b) = (probes(small, generic), probes(large, generic));
            let (a, b) = (a.saturating_sub(base), b.saturating_sub(base));
            // Per level past the first, the large depth asks at most twice
            // what the small one does: 44 at 13 and at 130, plain.
            let levels = |n: usize| u64::try_from(n - 1).expect("a depth");
            assert!(
                a > 0 && b * levels(small) <= 2 * a * levels(large),
                "layout probes past depth 1 at depth {small} and {large} \
                 (generic: {generic}): {a} and {b}"
            );
        }
    });
}

/// A list of a tuple doubled through `n` aliases over `i32`, so its
/// type takes 2^(n + 2) bytes, past `types.limit.value-size` from 29 on.
/// The source grows linearly in `n`.
fn list_of_doubled_i32(n: usize) -> String {
    let mut s = String::from("type D0 = i32\n");
    for i in 1..=n {
        let _ = writeln!(s, "type D{i} = (D{p}, D{p})", p = i - 1);
    }
    let _ = write!(
        s,
        "\npub fn main() -> void $ Console:\n    let xs: List[D{n}] = []\n    println(xs.len())\n"
    );
    s
}

// #2191: an ownership walk of scalar-only shared types is empty. Finding
// that fact must not flatten 2^depth scalar leaves to assign walk offsets.
#[test]
fn scalar_doubling_ownership_keeps_layout_work_linear() {
    on_test_stack(|| {
        let measure = |depth: usize| {
            let mut text = String::from("type D0 = i32\n");
            for i in 1..=depth {
                let _ = writeln!(text, "type D{i} = (D{p}, D{p})", p = i - 1);
            }
            let _ = write!(
                text,
                "fn make() -> D{depth}: panic(\"not reached\")\n\n\
                 let mut large: D{depth} = make()\n\n\
                 fn touch(value: &mut D{depth}) -> void: ()\n\n\
                 pub fn main() -> void: touch(&mut large)\n"
            );
            let ((out, leaves), parts) = hd_layout::work::count_layout_parts(|| {
                hd_layout::work::count_layout_leaves(|| {
                    compile(
                        &text,
                        &Goal::Program {
                            entry: "main".into(),
                        },
                    )
                })
            });
            let codes: Vec<_> = out.diags.code.iter().map(|c| c.as_str()).collect();
            assert_eq!(codes, ["type-too-large"], "{}", out.render());
            eprintln!("scalar ownership, depth {depth}: {leaves} leaves, {parts} parts");
            // The size-only layouts copy at most INDIRECT scalar leaves
            // per child, two children per level. A full physical layout
            // of even D28 would copy hundreds of millions instead.
            assert!(leaves <= 2 * hd_layout::INDIRECT as u64 * parts);
            parts
        };
        // Every root is oversized, so codegen must reject it without
        // materializing a valid global's genuinely required scalar ABI.
        // Grow the source by 13 and 26 further shared levels past D29.
        measure(29);
        let base = measure(29);
        let small = measure(42).saturating_sub(base);
        let large = measure(55).saturating_sub(base);
        assert!(
            small > 0 && large <= 2 * small,
            "13/26 added levels: {small}/{large} layout parts"
        );
    });
}

// Wasm: #2111, a type is checked against the value-size limit through its
// shape, its size, alignment and niche without its leaves, made once per
// distinct type from its parts' shapes: the layout copied each part's
// leaves first, so depth 130 laid out 2^28 leaves of its 28th level (6.9
// GB) before its 29th overflowed a `u32` sum. Depth 13 builds; depth 130
// is `type-too-large` after at most as many layouts per level.
#[test]
fn a_type_past_the_value_size_limit_stops_without_its_leaves() {
    on_test_stack(|| {
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let build = |n: usize| {
            hd_layout::work::count_layout_parts(|| compile(&list_of_doubled_i32(n), &goal))
        };
        // The first build lays out std's types too; depth 1 is then the
        // program's other layouts, which the depth adds to.
        build(1);
        let (_, base) = build(1);
        let (small, a) = build(13);
        assert!(!small.diags.has_errors(), "{}", small.render());
        let (large, b) = build(130);
        let codes: Vec<&str> = large.diags.code.iter().map(|c| c.as_str()).collect();
        assert_eq!(codes, ["type-too-large"], "{}", large.render());
        let (a, b) = (a.saturating_sub(base), b.saturating_sub(base));
        eprintln!("layout parts past depth 1: depth 13 {a}, depth 130 {b}");
        assert!(
            a > 0 && b <= 10 * a,
            "layout parts past depth 1 at depth 13 and 130: {a} and {b}"
        );
    });
}

// Checker and driver: #1893, a call through a bound names its dispatch
// set by one key in a body's init facts, and the module's summary lists
// each key's methods once: every body listed every impl method, so the
// summary was quadratic, and at 6,000 impls its `check` entry passed the
// disk cache's entry limit and a no-edit rerun checked everything again.
#[test]
fn bound_dispatch_writes_its_impls_once_per_module() {
    on_test_stack(|| {
        let bytes = |n: usize| {
            let mut src = MemorySources::default();
            src.insert("main.hd", &bound_dispatch_impls(n));
            let store = hd_cache::MemoryStore::default();
            let host = hd_testkit::serial_host(&src, &store);
            let cold = build(&host, "app", &Goal::Analyze);
            assert!(cold.diags.is_empty(), "{n}: {}", cold.render());
            let written = store.bytes();
            let warm = build(&host, "app", &Goal::Analyze);
            assert!(
                warm.counters.modules_checked.is_empty(),
                "{n}: a rerun with no edit checked {:?}",
                warm.counters.modules_checked
            );
            assert_eq!(store.bytes(), written, "{n}: a rerun wrote entries");
            written
        };
        let (small, large) = (bytes(200), bytes(2_000));
        assert!(
            large <= 12 * small,
            "cache bytes for 200 and 2,000 impls: {small} and {large}"
        );
    });
}

// Checker and driver: #1936, a call through a trait value names its
// dispatch set by one key in each body's init facts, as a call through a
// bound does (`bound_dispatch_names_its_impls_once_per_module`): n
// bodies calling through `&dyn Get` with n impls of `Get` in the module
// store n keys, not n^2 methods, and the summary lists the key's methods
// once.
#[test]
fn trait_value_dispatch_writes_its_impls_once_per_module() {
    on_test_stack(|| {
        let bytes = |n: usize| {
            let mut src = MemorySources::default();
            src.insert("main.hd", &trait_value_dispatch_impls(n));
            let store = hd_cache::MemoryStore::default();
            let host = hd_testkit::serial_host(&src, &store);
            let out = build(&host, "app", &Goal::Analyze);
            assert!(out.diags.is_empty(), "{n}: {}", out.render());
            store.bytes()
        };
        let (small, large) = (bytes(200), bytes(2_000));
        assert!(
            large <= 12 * small,
            "cache bytes for 200 and 2,000 impls: {small} and {large}"
        );
    });
}

/// A list type and literal nested `n` deep in one binding: the scale
/// check's `list-type-nest` shape.
fn list_type_nest(n: usize) -> String {
    let ty = format!("{}i32{}", "List[".repeat(n), "]".repeat(n));
    let value = format!("{}t{}", "[".repeat(n), "]".repeat(n));
    format!(
        "pub fn main() -> void $ Console:\n    let t = +0\n    let xs: {ty} = {value}\n    t = i32(xs.len())\n    println(\"$t\")\n"
    )
}

// Collection: #1915, a type's layout hash reads the declarations it
// reaches from one Merkle hash per distinct type, memoized for the
// build: each of a nest's n types walked the whole type below it.
#[test]
fn nested_list_types_hash_each_type_once() {
    on_test_stack(|| {
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let steps = |n: usize| {
            let (out, steps) =
                hd_mono::work::count_type_steps(|| compile(&list_type_nest(n), &goal));
            assert!(!out.diags.has_errors(), "{n}: {}", out.render());
            steps
        };
        let (small, large) = (steps(15), steps(150));
        assert!(
            small > 0 && large <= 10 * small + 100,
            "type steps at depth 15 and 150: {small} and {large}"
        );
    });
}

/// Inline `if` values nested `n` deep: the scale check's `if-expr-nest`.
fn if_value_nest(n: usize) -> String {
    format!(
        "pub fn main() -> void $ Console:\n    let t = +1\n    t = {}t{}\n    println(\"$t\")\n",
        "if t > 0: (".repeat(n),
        ") else: +0".repeat(n)
    )
}

/// `||` and `&&` values nested `n` deep: the scale check's `bool-nest`.
fn logic_value_nest(n: usize) -> String {
    format!(
        "pub fn main() -> void $ Console:\n    let t = +1\n    b := {}true{}\n    if b:\n        t = t + 1\n    println(\"$t\")\n",
        "(t < 1 || !(t >= 2 && ".repeat(n),
        "))".repeat(n)
    )
}

/// `n` inline `if` values one after another in one body.
fn if_value_run(n: usize) -> String {
    let mut s = String::from("pub fn main() -> void $ Console:\n    let t = +1\n");
    for _ in 0..n {
        s.push_str("    t = if t > 0: t + 1 else: +0\n");
    }
    s.push_str("    println(\"$t\")\n");
    s
}

/// A generated program, its size n, and what it prints at size k.
type ValueShape = (&'static str, fn(usize) -> String, usize, fn(usize) -> usize);

/// Runs the program `out` linked and checks what it prints. A work test
/// runs only its largest size: the smaller programs repeat the same code
/// fewer times, so their output proves nothing the largest's does not,
/// and each run is a Node process.
fn runs_and_prints(name: &str, out: &Output, printed: &str) {
    let ran = crate::release_profile_run::run_wasm(name, out.wasm.as_deref().expect("links"));
    assert!(
        ran.status.success(),
        "{name}: {}",
        String::from_utf8_lossy(&ran.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&ran.stdout), printed, "{name}");
}

// Emitter: #1905, #1913, rule 6 of the local cleanup (a value `if` whose
// arms each set one local) rewrote one `if` per pass over the body, and
// rule 20 copied the body for each value `if` it tested, so a body's value
// `if`s, nested or one after another, cost their count times its length.
// Now one pass rewrites every rule 6 `if`, and rule 20 copies only for a
// rewrite, which counts as work. The largest program runs and prints its value.
#[test]
fn value_ifs_rewrite_in_one_pass_over_the_body() {
    on_test_stack(|| {
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let work = |name: &str, source: String, printed: Option<String>| {
            let (out, work) = hd_wasm::work::count_emission(|| compile(&source, &goal));
            assert!(!out.diags.has_errors(), "{name}: {}", out.render());
            if let Some(printed) = printed {
                runs_and_prints(name, &out, &printed);
            }
            work
        };
        let shapes: [ValueShape; 3] = [
            // An entry nests more than two levels: 50 stays below the limit.
            ("if-value-nest", if_value_nest, 5, |_| 1),
            ("logic-value-nest", logic_value_nest, 5, |_| 2),
            ("if-value-run", if_value_run, 100, |n| n + 1),
        ];
        for (name, generate, n, printed) in shapes {
            let zero = work(name, generate(0), None);
            let small = work(name, generate(n), None) - zero;
            let large = work(
                name,
                generate(10 * n),
                Some(format!("{}\n", printed(10 * n))),
            ) - zero;
            assert!(
                small > 0 && large <= 12 * small,
                "{name}: control work over the empty body at {n} and {}: {small} and {large}",
                10 * n
            );
        }
    });
}

/// `for` (or `while`) loops nested `n` deep, each level adding one: the
/// scale check's `for-nest` and `while-nest` shapes.
fn loop_nest(n: usize, kind: &str) -> String {
    let mut s = String::from("pub fn main() -> void $ Console:\n    let t = +0\n");
    for i in 0..n {
        let indent = "    ".repeat(i + 1);
        if kind == "for" {
            let _ = writeln!(s, "{indent}for k{i} in 0..1:");
        } else {
            let _ = writeln!(s, "{indent}while t < {}:", i + 1);
        }
        let _ = writeln!(s, "{indent}    t = t + 1");
    }
    s.push_str("    println(\"$t\")\n");
    s
}

/// `n` loops one after another, each over a list by its index: the
/// range-index proof lists each loop's instructions and the statements
/// before it.
fn list_loop_run(n: usize) -> String {
    let mut s =
        String::from("pub fn main() -> void $ Console:\n    xs := [1, 2, 3]\n    let t = +0\n");
    for _ in 0..n {
        s.push_str("    for i in 0..xs.len():\n        t = t + xs[i]\n");
    }
    s.push_str("    println(\"$t\")\n");
    s
}

/// `n` loops one after another below one length read: each loop's
/// region of the list is the hoisting pass's, not a walk of every loop
/// before it.
fn shared_length_loop_run(n: usize) -> String {
    let mut s = String::from(
        "pub fn main() -> void $ Console:\n    xs := [1, 2, 3]\n    m := xs.len()\n    let t = +0\n",
    );
    for _ in 0..n {
        s.push_str("    for i in 0..m:\n        t = t + xs[i]\n");
    }
    s.push_str("    println(\"$t\")\n");
    s
}

/// `n` loops one after another, each over its own list by its index:
/// each list's aliases are walked once, over what reaches that list
/// (#1982).
fn list_loop_run_distinct(n: usize) -> String {
    let mut s = String::from("pub fn main() -> void $ Console:\n    let t = +0\n");
    for k in 0..n {
        let _ = writeln!(s, "    xs{k} := [1, 2, 3]");
        let _ = writeln!(s, "    for i in 0..xs{k}.len():\n        t = t + xs{k}[i]");
    }
    s.push_str("    println(\"$t\")\n");
    s
}

/// `n` falling-index loops one after another over one list (#1982): each
/// asks which accesses checked its entry index.
fn falling_loop_run(n: usize) -> String {
    let mut s =
        String::from("pub fn main() -> void $ Console:\n    xs := [1, 2, 3]\n    let t = +0\n");
    for k in 0..n {
        let _ = writeln!(s, "    let top{k}: usize = 2\n    t = t + xs[top{k}]");
        let _ = writeln!(s, "    let v{k}: usize = top{k}\n    while v{k} > 0:");
        let _ = writeln!(s, "        t = t + xs[v{k} - 1]\n        v{k} = v{k} - 1");
    }
    s.push_str("    println(\"$t\")\n");
    s
}

/// `n` masked-index loops one after another over one list (#1982), each
/// under its own length test.
fn masked_loop_run(n: usize) -> String {
    let mut s = String::from(
        "pub fn main() -> void $ Console:\n    xs := [1, 2, 3]\n    let t = +0\n    let m: usize = 3\n",
    );
    for _ in 0..n {
        s.push_str("    if xs.len() > 0:\n        for i in 0..m:\n");
        s.push_str("            t = t + xs[i & (xs.len() - 1)]\n");
    }
    s.push_str("    println(\"$t\")\n");
    s
}

fn build_at(source: &str, level: hd_driver::OptLevel) -> Output {
    let mut src = MemorySources::default();
    src.insert("main.hd", source);
    let store = crate::warm_store();
    let host = hd_testkit::serial_host(&src, &store);
    let packages = hd_driver::Packages {
        level,
        ..hd_driver::Packages::default()
    };
    hd_driver::build_packages(
        &host,
        "app",
        &packages,
        &Goal::Program {
            entry: "main".into(),
        },
    )
}

// Emitter: #1916, each loop's list proofs scanned every instruction of
// the body and built each one's block path to ask whether the loop held
// it: cubic in a nest, quadratic in a run of loops. The body's block tree
// is now numbered once in preorder, a loop's instructions are a slice of
// it, and only a proof whose cheap tests pass asks for them. #1982: the
// counter also counts the whole-body pass (the list facts, once per
// body), which each loop repeated, so a run of loops was quadratic. Each
// list's stability is now its region row of the hoisting pass (#2175).
// The proofs run in `hd_opt::prove`, which counts its scans; the emitter
// asks no loop question since #2175 step 6 deleted its guard pass.
#[test]
fn loop_proofs_list_each_loops_instructions_from_one_tree() {
    on_test_stack(|| {
        let work = |name: &str, source: String, level, printed: Option<String>| {
            let (out, work) = hd_opt::prove::count_scans(|| build_at(&source, level));
            assert!(!out.diags.has_errors(), "{name}: {}", out.render());
            if let Some(printed) = printed {
                runs_and_prints(name, &out, &printed);
            }
            work
        };
        let shapes: [ValueShape; 8] = [
            // A level nests two deep: 70 levels stay below the nesting limit.
            ("for-nest", |n| loop_nest(n, "for"), 7, |n| n),
            ("while-nest", |n| loop_nest(n, "while"), 7, |n| n),
            ("list-loop-run", list_loop_run, 100, |n| 6 * n),
            ("distinct-list-loop-run", list_loop_run_distinct, 100, |n| {
                6 * n
            }),
            ("shared-length-loop-run", shared_length_loop_run, 100, |n| {
                6 * n
            }),
            ("param-length-loop-run", param_length_loop_run, 100, |n| {
                3 * n
            }),
            ("falling-loop-run", falling_loop_run, 100, |n| 6 * n),
            ("masked-loop-run", masked_loop_run, 100, |n| 5 * n),
        ];
        for level in [hd_driver::OptLevel::Dev, hd_driver::OptLevel::Optimized] {
            for (name, generate, n, printed) in shapes {
                let run = |k, printed| work(name, generate(k), level, printed);
                // The first build proves the std bodies the run then reuses.
                run(0, None);
                let zero = run(0, None);
                let small = run(n, None) - zero;
                let large = run(10 * n, Some(format!("{}\n", printed(10 * n)))) - zero;
                assert!(
                    small > 0 && large <= 12 * small,
                    "{name} {level:?}: loop scans over the empty body at {n} and {}: {small} and {large}",
                    10 * n
                );
            }
        }
    });
}

/// `n` loops below one length read of a by-value list parameter, each
/// pushing onto another list: the parameter's list keeps its length across
/// the push, a call that may write, so its region is the hoisting pass's,
/// not a walk of every loop before it.
fn param_length_loop_run(n: usize) -> String {
    let mut s = String::from(
        "fn total(xs: List[i64]) -> i64:\n    m := xs.len()\n    let mut out: List[i64] = []\n",
    );
    for _ in 0..n {
        s.push_str("    for i in 0..m:\n        out.push(xs[i])\n");
    }
    s.push_str("    i64(out.len())\n\npub fn main() -> void $ Console:\n    println(total([1i64, 2, 3]))\n");
    s
}

/// A program generator by size.
type Generate = fn(usize) -> String;

/// A tuple type, value and pattern nested `n` deep with two values a
/// level, `(i32, i32, (i32, i32, ...))`: over 16 values from 8 levels on.
fn tuple_pair_nest(n: usize) -> String {
    let ty = format!("{}i32{}", "(i32, i32, ".repeat(n), ")".repeat(n));
    let value = format!("{}t{}", "(t, t, ".repeat(n), ")".repeat(n));
    let mut pattern = String::from("z");
    for i in (0..n).rev() {
        pattern = format!("(a{i}, b{i}, {pattern})");
    }
    format!(
        "pub fn main() -> void $ Console:\n    let t = +1\n    let x: {ty} = {value}\n    let {pattern} = x\n    t = z\n    println(\"$t\")\n"
    )
}

// Emitter: #2400, a nested tuple pattern reads each column from the one
// above (`Read [%c .1]`), and each read copied the suffix tuple into
// locals of its own: O(depth^2) locals, whose liveness the link's
// coalescing then walked: a dev link with no `opt::locals` before it went
// 30,379 -> 181,676 steps at 32 -> 128 levels. A field read that counts
// nothing (or borrows) now names its part of the value's locals: 22,576
// -> 27,916.
#[test]
fn nested_tuple_pattern_columns_copy_no_suffix() {
    on_test_stack(|| {
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let work = |k: usize| {
            let (out, work) = hd_wasm::work::count_emission(|| compile(&tuple_nest(k), &goal));
            assert!(!out.diags.has_errors(), "{k}: {}", out.render());
            work
        };
        work(0);
        let zero = work(0);
        let small = work(32) - zero;
        let large = work(128) - zero;
        assert!(
            small > 0 && large <= 5 * small,
            "liveness work over the empty body at 32 and 128 levels: {small} and {large}"
        );
    });
}

/// A tuple of `string`s nested `n` deep, built and dropped whole: the
/// scale check's `tuple-nest-string` without its pattern.
fn string_tuple_nest(n: usize) -> String {
    let ty = format!("{}string{}", "(string, ".repeat(n), ")".repeat(n));
    let value = format!("{}t{}", "(t, ".repeat(n), ")".repeat(n));
    format!(
        "pub fn main() -> void $ Console:\n    let t = \"s\"\n    let x: {ty} = {value}\n    println(\"ok\")\n"
    )
}

// Emit: #2402, the release of a tuple kept by address counts each nested
// tuple in place, calling that type's in-place shim. Emitting the call
// asked for the part type's whole count layout, which queued its by-value
// shims too, each O(its leaves), though no call site uses them: O(depth^2)
// instructions emitted. rustc's `drop_in_place::<(String, (String, ..))>`
// calls the inner tuple's glue and nothing else, as the in-place shims do.
#[test]
fn a_nested_tuple_release_emits_no_unused_count_shims() {
    on_test_stack(|| {
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let work = |k: usize| {
            let (out, work) =
                hd_wasm::work::count_emission(|| compile(&string_tuple_nest(k), &goal));
            assert!(!out.diags.has_errors(), "{k}: {}", out.render());
            work
        };
        // Each size's work over the one 4x smaller: the program's own
        // emission, std's common part cancelling out.
        let (k4, k16, k64) = (work(4), work(16), work(64));
        let (small, large) = (k16 - k4, k64 - k16);
        assert!(
            small > 0 && large <= 5 * small,
            "emitted body instructions from 4 to 16 and from 16 to 64 levels: {small} and {large}"
        );
    });
}

/// Local functions nested `n` deep, the innermost returning: the scale
/// check's `fn-nest`.
fn fn_nest(n: usize) -> String {
    let mut s = String::from("fn outer(x0: i32) -> i32:\n");
    for k in 1..=n {
        let _ = writeln!(s, "{}fn f{k}(x{k}: i32) -> i32:", "    ".repeat(k));
    }
    let _ = writeln!(s, "{}return x{n}", "    ".repeat(n + 1));
    for k in (1..=n).rev() {
        let _ = writeln!(s, "{}f{k}(x{})", "    ".repeat(k), k - 1);
    }
    s.push_str("\npub fn main() -> void $ Console:\n    println(\"${outer(1)}\")\n");
    s
}

// Emit: layout A (#1436) gave each sub-body naming a local function's
// static object a vtable, so the merge emits its unit again in order. The
// re-emission had no facts cell and computed the whole body's facts once
// per sub-body: O(depth^2) for `fn-nest`. It now keeps the cell its
// siblings share, as the parallel emission does.
#[test]
fn nested_local_functions_compute_their_body_facts_once() {
    on_test_stack(|| {
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let work = |k: usize| {
            let (out, work) = hd_wasm::work::count_emission(|| compile(&fn_nest(k), &goal));
            assert!(!out.diags.has_errors(), "{k}: {}", out.render());
            work
        };
        let (k4, k16, k64) = (work(4), work(16), work(64));
        let (small, large) = (k16 - k4, k64 - k16);
        assert!(
            small > 0 && large <= 5 * small,
            "use facts from 4 to 16 and from 16 to 64 levels: {small} and {large}"
        );
    });
}

/// `n` functions, each called once from `main` as `t = f0000(t)`: the
/// scale check's `fn-items`.
fn fn_items(n: usize) -> String {
    let mut s = String::new();
    for k in 0..n {
        let _ = writeln!(s, "fn f{k:04}(x: i32) -> i32: x + 3\n");
    }
    s.push_str("pub fn main() -> void $ Console:\n    let t = +0\n");
    for k in 0..n {
        let _ = writeln!(s, "    t = f{k:04}(t)");
    }
    s.push_str("    println(\"$t\")\n");
    s
}

/// `n` closures of `main`, each capturing `t` and called once: the scale
/// check's `closures`.
fn closure_items(n: usize) -> String {
    let mut s = String::from("pub fn main() -> void $ Console:\n    let t = +0\n");
    for k in 0..n {
        let _ = writeln!(s, "    c{k} := fn(x: i32) -> i32: x + t\n    t = c{k}(+1)");
    }
    s.push_str("    println(\"$t\")\n");
    s
}

// Verifier: #2444, the read-after-move walk kept one state bit per move
// site, so each `Store` of a local refilled, and each read of it checked,
// every move of that local in the body: `main`'s n `t = f0000(t)` cost
// O(n^2). The walk now keeps one bit per moved place, as rustc's
// `MaybeUninitializedPlaces` keeps one per `MovePathIndex`. Its place
// index was one for the body, so each of n closures' reads of `t` visited
// every closure's path of `t`: it is now one per sub-body.
#[test]
fn moves_of_one_place_verify_in_linear_place_work() {
    use hd_driver::{Packages, build_packages};
    on_test_stack(|| {
        let work = |program: fn(usize) -> String, n: usize| {
            let mut src = MemorySources::default();
            let text = program(n);
            src.insert("main.hd", &text);
            let store = crate::warm_store();
            let host = hd_testkit::serial_host(&src, &store);
            let packages = Packages {
                verify_own: true,
                ..Packages::default()
            };
            let goal = Goal::Program {
                entry: "main".into(),
            };
            let (out, work) = hd_tir::work::count_empty_place_work(|| {
                build_packages(&host, "app", &packages, &goal)
            });
            assert!(!out.diags.has_errors(), "{n}: {}", out.render());
            work
        };
        // The first build verifies std's bodies into the shared store.
        work(fn_items, 0);
        for (name, program) in [
            ("functions", fn_items as fn(usize) -> String),
            ("closures", closure_items),
        ] {
            let (n1, n4, n16) = (work(program, 25), work(program, 100), work(program, 400));
            let (small, large) = (n4 - n1, n16 - n4);
            assert!(
                small > 0 && large <= 5 * small,
                "place-verifier work from 25 to 100 and from 100 to 400 {name}: {small} and {large}"
            );
        }
    });
}

// Emit: #2402, a tuple literal stored each part in fresh locals, so a
// nest of `n` literals copied each level's whole suffix again: O(n^2)
// locals and instructions before the link's coalescing removed them,
// which the liveness work over that body paid. A part moved into the
// literal now keeps its locals, as rustc's `DestinationPropagation`
// makes `_2` the place `_3.1` for `_3 = (_1, move _2)`.
#[test]
fn a_nested_string_tuple_literal_copies_each_leaf_once() {
    on_test_stack(|| {
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let work = |k: usize| {
            let (out, work) =
                hd_wasm::work::count_emission(|| compile(&string_tuple_nest(k), &goal));
            assert!(!out.diags.has_errors(), "{k}: {}", out.render());
            work
        };
        work(0);
        let zero = work(0);
        let small = work(32) - zero;
        let large = work(128) - zero;
        assert!(
            small > 0 && large <= 5 * small,
            "liveness work over the empty body at 32 and 128 levels: {small} and {large}"
        );
    });
}

/// A tuple of `string`s nested `n` deep, matched through a reference by
/// one nested pattern that binds its deepest leaf.
fn reference_match_nest(n: usize) -> String {
    let ty = format!("{}string{}", "(string, ".repeat(n), ")".repeat(n));
    let value = format!("{}t{}", "(t, ".repeat(n), ")".repeat(n));
    let mut pattern = String::from("z");
    for i in (0..n).rev() {
        pattern = format!("(a{i}, {pattern})");
    }
    format!(
        "fn last(x: {ty}) -> string:\n    match &x:\n        {pattern} => z\n\n\
         pub fn main() -> void $ Console:\n    let t = \"s\"\n    println(last({value}))\n"
    )
}

// Ownership: #2402, each payload read of a deep pattern matched through
// `&x` walked its chain of reads up to the match's subject, and was
// re-rooted at the scrutinee with its whole projection: O(depth^2) steps
// and place words. Now one tour of the reads' root forest answers each
// read, and a payload keeps its one link to the payload above it.
#[test]
fn a_deep_match_through_a_reference_walks_each_read_once() {
    on_test_stack(|| {
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let work = |k: usize| {
            let (out, work) =
                hd_tir::work::count_match_read_work(|| compile(&reference_match_nest(k), &goal));
            assert!(!out.diags.has_errors(), "{k}: {}", out.render());
            work
        };
        // A pattern of depth 0 binds the reference itself. The first build
        // fills what the run's memo then keeps of std, so each later size
        // counts its program's own reads.
        work(8);
        let (small, large) = (work(32), work(128));
        assert!(
            small > 0 && large <= 5 * small,
            "match-reference read work at 32 and 128 levels: {small} and {large}"
        );
    });
}

/// `k` units of one module each, every module calling `get` on the
/// struct `S` of the root unit's `shared` module: lane 126's measure
/// of the unit slots a module's view scans per receiver head.
fn modules_in_many_units_call_one_type(k: usize) -> MemorySources {
    let mut src = MemorySources::default();
    src.insert(
        "shared.hd",
        "pub trait Get:\n    fn get(&self) -> i32\n\npub struct S:\n    pub v: i32\n\nimpl Get for S:\n    fn get(&self) -> i32: self.v\n",
    );
    for i in 0..k {
        src.insert(
            &format!("d{i}/m.hd"),
            &format!("use pkg.shared.{{S, Get}}\n\npub fn call{i}(s: S) -> i32: s.get()\n"),
        );
    }
    src.insert(
        "main.hd",
        "pub fn main() -> void $ Console:\n    println(\"0\")\n",
    );
    src
}

// Driver and solver: each module's impl view held a slot per unit of
// the program, made per module (`closure_impls`) and scanned once per
// receiver head (`Impls::tables_at`), so k modules in k units cost
// k^2. The view now holds its closure's units alone (`UnitSlots`).
#[test]
fn modules_in_many_units_scan_their_view_once_per_head() {
    on_test_stack(|| {
        let work = |k: usize| {
            let src = modules_in_many_units_call_one_type(k);
            let store = crate::warm_store();
            let host = hd_testkit::serial_host(&src, &store);
            let (out, slots) =
                hd_types::work::count_view_slots(|| build(&host, "app", &Goal::Analyze));
            assert!(out.diags.is_empty(), "{k}: {}", out.render());
            slots
        };
        let (small, large) = (work(100), work(1_000));
        assert!(
            small > 0 && large <= 12 * small,
            "view slots at 100 and 1,000 units: {small} and {large}"
        );
    });
}

// Emitter: #1918, the walk for a release's `Drop` calls entered every
// inline part of each value it released, so each level of an option or
// tuple nest walked the `i` levels below it: O(depth^2). A part that
// holds no `Drop` value is now skipped, by the link's memo of
// `holds_drop`.
//
// The tuple nest holds two values a level, so at both sizes its tuple is
// over the 16 values a local keeps in memory (#2031): one-value levels
// put 13 values at 12 and 121 at 120, comparing a local of leaves with
// one written in place, two code paths and not one at two sizes.
#[test]
fn drop_call_walks_skip_parts_without_a_drop_value() {
    on_test_stack(|| {
        let shapes: [(&str, Generate); 2] = [
            ("tuple-pair-nest", tuple_pair_nest),
            ("option-nest", option_nest),
        ];
        let goal = Goal::Program {
            entry: "main".into(),
        };
        // A level nests one bracket deep: 120 stays below the limit. The
        // sizes differ from the copy test's, whose checker memo a build
        // here would fill.
        let n = 12;
        for (name, generate) in shapes {
            let work = |k: usize| {
                let (out, work) =
                    hd_layout::work::count_member_layouts(|| compile(&generate(k), &goal));
                assert!(!out.diags.has_errors(), "{name} {k}: {}", out.render());
                work
            };
            let zero = work(0);
            let small = work(n) - zero;
            let large = work(10 * n) - zero;
            assert!(
                small > 0 && large <= 12 * small,
                "{name}: drop walk and member layouts over the empty body at {n} and {}: {small} and {large}",
                10 * n
            );
        }
    });
}

/// `n` statements each testing a `&&` value: rule 20's `if` with an
/// empty other arm.
fn and_if_run(n: usize) -> String {
    let mut s = String::from("pub fn main() -> void $ Console:\n    let t = +1\n");
    for _ in 0..n {
        s.push_str("    if t > 0 && t < 5:\n        t = t + 1\n");
    }
    s.push_str("    println(\"$t\")\n");
    s
}

/// `n` statements each testing a `||` value: rule 20's block form.
fn or_if_run(n: usize) -> String {
    and_if_run(n).replace("t > 0 && t < 5", "t > 3 || t > 0")
}

/// `n` statements each testing a negated `||` value: the `if` form with
/// an empty other arm and the value flipped.
fn not_or_if_run(n: usize) -> String {
    and_if_run(n).replace("t > 0 && t < 5", "!(t > 3 || t < 0)")
}

/// `n` statements each testing a `||` value with both arms written.
fn or_else_run(n: usize) -> String {
    and_if_run(n).replace(
        "    if t > 0 && t < 5:\n        t = t + 1\n",
        "    if t > 3 || t > 0:\n        t = t + 1\n    else:\n        t = t - 1\n",
    )
}

/// `n` loops each going on early on a `&&` value: a `br_if` to a loop.
fn and_continue_run(n: usize) -> String {
    and_if_run(n).replace(
        "    if t > 0 && t < 5:\n        t = t + 1\n",
        "    while t < 3:\n        t = t + 1\n        if t > 0 && t < 2:\n            continue\n",
    )
}

/// `n` loops each testing a `&&` value: rule 20's `br_if` forms.
fn and_while_run(n: usize) -> String {
    and_if_run(n).replace("    if t > 0 && t < 5:", "    while t > 0 && t < 3:")
}

// Emitter: #1978, rule 20 (a `&&` or `||` value feeding a branch) rewrote
// one site per pass over the body, so a body of n such conditions cost n
// passes. Now one pass names each branch's target by its label, rewrites
// every site that overlaps no other, and names the depths again.
#[test]
fn branch_feeding_logic_values_rewrite_in_one_pass_over_the_body() {
    on_test_stack(|| {
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let work = |name: &str, source: String, printed: Option<String>| {
            let (out, work) = hd_wasm::work::count_emission(|| compile(&source, &goal));
            assert!(!out.diags.has_errors(), "{name}: {}", out.render());
            if let Some(printed) = printed {
                runs_and_prints(name, &out, &printed);
            }
            work
        };
        let shapes: [ValueShape; 6] = [
            ("and-if-run", and_if_run, 100, |n| (n + 1).min(5)),
            ("not-or-if-run", not_or_if_run, 100, |n| (n + 1).min(4)),
            ("or-else-run", or_else_run, 100, |n| n + 1),
            ("and-continue-run", and_continue_run, 100, |n| {
                if n == 0 { 1 } else { 3 }
            }),
            ("or-if-run", or_if_run, 100, |n| n + 1),
            ("and-while-run", and_while_run, 100, |n| {
                if n == 0 { 1 } else { 3 }
            }),
        ];
        for (name, generate, n, printed) in shapes {
            let zero = work(name, generate(0), None);
            let small = work(name, generate(n), None) - zero;
            let large = work(
                name,
                generate(10 * n),
                Some(format!("{}\n", printed(10 * n))),
            ) - zero;
            assert!(
                small > 0 && large <= 12 * small,
                "{name}: control work over the empty body at {n} and {}: {small} and {large}",
                10 * n
            );
        }
    });
}

/// A generic struct instantiated `n` deep through a generic function, on
/// an integer literal: the scale check's `generic-nest`.
fn generic_nest(n: usize) -> String {
    format!(
        "struct W[T]:\n    v: T\n\nfn wrap[T](x: T) -> W[T]: W {{ v: x }}\n\npub fn main() -> void $ Console:\n    let t = +0\n    w := {}t{}\n    t = w{}\n    println(\"$t\")\n",
        "wrap(".repeat(n),
        ")".repeat(n),
        ".v".repeat(n)
    )
}

/// A generic newtype nested `n` deep by a call per level: each level's
/// value `N^i[i32]` is a newtype over the level below.
fn newtype_nest(n: usize) -> String {
    format!(
        "type N[T](T)\n\nfn wrap[T](x: T) -> N[T]: N(x)\n\npub fn main() -> void $ Console:\n    let t = +0\n    w := {}t{}\n    println(\"${{t}}\")\n    _ := w\n",
        "wrap(".repeat(n),
        ")".repeat(n),
    )
}

/// `source` with its `wrap` never inlined, so an optimized build keeps
/// the call chain the static-value proof walks.
fn kept_calls(source: &str) -> String {
    format!(
        "use std.meta.inline\n\n{}",
        source.replacen("fn wrap", "@inline(.Never)\nfn wrap", 1)
    )
}

/// [`generic_nest`] with nine parameters: each level's type
/// `W^i[?t, ?a, ..., ?h]` holds the level below and the same eight
/// literal variables, nine variables in all, which stay unbound to the
/// body's end.
fn wide_generic_nest(n: usize) -> String {
    let params = "T, A, B, C, D, E, F, G, H";
    let fields = "v: T, a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H";
    let mut s = format!(
        "struct W[{params}]:\n{}\n\nfn wrap[{params}](v: T, a: A, b: B, c: C, d: D, e: E, f: F, g: G, h: H) -> W[{params}]:\n    W {{ v: v, a: a, b: b, c: c, d: d, e: e, f: f, g: g, h: h }}\n\npub fn main() -> void $ Console:\n    let t = +0\n",
        fields
            .split(", ")
            .map(|f| format!("    {f}"))
            .collect::<Vec<_>>()
            .join("\n")
    );
    for x in ["a", "b", "c", "d", "e", "f", "g", "h"] {
        let _ = writeln!(s, "    let {x} = +0");
    }
    let _ = writeln!(
        s,
        "    w := {}t{}\n    t = w{}\n    println(\"$t $a $b $c $d $e $f $g $h\")",
        "wrap(".repeat(n),
        ", a, b, c, d, e, f, g, h)".repeat(n),
        ".v".repeat(n)
    );
    s
}

/// [`generic_nest`] inside a generic function, on its parameter: each
/// level's type `W^i[T]` holds the parameter, not a variable.
fn generic_nest_in_generic(n: usize) -> String {
    format!(
        "struct W[T]:\n    v: T\n\nfn wrap[T](x: T) -> W[T]: W {{ v: x }}\n\nfn nest[T](t: T) -> T:\n    w := {}t{}\n    w{}\n\npub fn main() -> void $ Console:\n    t := nest(+0)\n    println(\"$t\")\n",
        "wrap(".repeat(n),
        ")".repeat(n),
        ".v".repeat(n)
    )
}

// Checker: #1991, the canonical-fold memo kept only types with at most
// eight inference variables, so each level of a nest whose types carry
// nine re-folded the whole type below it: O(depth^2) type nodes. #2005,
// `InferTable::resolve`'s open-resolution memo likewise kept only
// results with at most four. Every fold and every resolution is kept now.
#[test]
fn wide_generic_nest_folds_each_level_once() {
    on_test_stack(|| {
        let nodes = |n: usize| {
            let (out, nodes) =
                hd_types::work::count_type_nodes(|| compile(&wide_generic_nest(n), &Goal::Analyze));
            assert!(!out.diags.has_errors(), "{n}: {}", out.render());
            nodes
        };
        // The first build also checks what the run's memo then keeps.
        nodes(0);
        let zero = nodes(0);
        let (small, large) = (nodes(3) - zero, nodes(30) - zero);
        assert!(
            small > 0 && large <= 11 * small,
            "type nodes at depth 3 and 30: {small} and {large}"
        );
    });
}

// Checker: #1912, each level of a generic nest asks `Copy` of its
// argument's type `W^i[X]` (the default bound), and the `Copy` row walked
// the whole type, the goal's canonical fold folded it, the instantiation
// cycle check walked it for parameters, and the call's search for
// variables behind a reference walked it: O(depth^2) type nodes. Now
// each walk stops at a part an earlier goal or call answered.
#[test]
fn generic_nest_checks_walk_each_level_once() {
    on_test_stack(|| {
        let shapes: [(&str, Generate); 2] = [
            ("generic-nest", generic_nest),
            ("generic-nest-in-generic", generic_nest_in_generic),
        ];
        for (name, generate) in shapes {
            let nodes = |n: usize| {
                let (out, nodes) =
                    hd_types::work::count_type_nodes(|| compile(&generate(n), &Goal::Analyze));
                assert!(!out.diags.has_errors(), "{name} {n}: {}", out.render());
                nodes
            };
            // The first build also checks what the run's memo then keeps.
            nodes(0);
            let zero = nodes(0);
            // The sizes differ from the other generic nest tests', whose
            // builds the shared store keeps.
            let (small, large) = (nodes(2) - zero, nodes(20) - zero);
            assert!(
                small > 0 && large <= 12 * small,
                "{name}: type nodes at depth 2 and 20: {small} and {large}"
            );
        }
    });
}

// Ownership and emitter: #1912, each instance of a generic nest's `wrap`
// asked whether its types hold a `Drop` value with a memo of the body's
// own, walking `W^i` to its depth in the instance for level `i`: a cost
// of O(depth^2). Now the run keeps one memo of `Drop` answers. The
// programs build optimized, with `wrap` kept a call per level.
#[test]
fn generic_nest_builds_walk_each_level_once() {
    on_test_stack(|| {
        let shapes: [(&str, Generate); 2] = [
            ("generic-nest", generic_nest),
            ("generic-nest-in-generic", generic_nest_in_generic),
        ];
        for (name, generate) in shapes {
            let work = |n: usize| {
                let (out, nodes) = hd_layout::work::count_member_layouts(|| {
                    build_at(&kept_calls(&generate(n)), hd_driver::OptLevel::Optimized)
                });
                assert!(!out.diags.has_errors(), "{name} {n}: {}", out.render());
                nodes
            };
            // Depth 4 is the base: a program with no `wrap` call reaches
            // fewer std bodies. Depth 1 warms what the run's caches keep,
            // so each measured program is built for the first time, at
            // sizes no other test builds. 31 stays below the instantiation
            // depth limit of 32, so the levels over the base are 3 and 27.
            work(1);
            let base = work(4);
            let (small, large) = (work(7), work(31));
            let (small, large) = (small - base, large - base);
            assert!(
                small > 0 && large <= 11 * small,
                "{name}: member layouts and Drop answers at depth 7 and 31 over 4: {small} and {large}"
            );
        }
    });
}

// Driver and emitter: #3342, the declarations a body's or a unit's
// fingerprint names were found by a walk of its types, and the closures an
// emit unit's key reads by a walk of its instance's types, each walk with
// a visited set of its own. The instance of `wrap` at level i names
// `W^i`, so each walk went i deep: O(depth^2) type visits. Now each
// type's set is made once for the run (declarations) or the link
// (closures), from its parts' sets.
#[test]
fn generic_nest_fingerprints_visit_each_type_once() {
    on_test_stack(|| {
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let work = |n: usize| {
            let ((out, closures), decls) = hd_driver::work::count_type_def_visits(|| {
                hd_wasm::work::count_closure_type_visits(|| compile(&generic_nest(n), &goal))
            });
            assert!(!out.diags.has_errors(), "{n}: {}", out.render());
            (decls, closures)
        };
        // Depth 1 warms what the run's caches keep; no other test builds
        // these programs, so each is built for the first time.
        work(1);
        let base = work(4);
        let (small, large) = (work(7), work(28));
        for (name, small, large) in [
            ("declaration sets", small.0 - base.0, large.0 - base.0),
            ("closure sets", small.1 - base.1, large.1 - base.1),
        ] {
            // 24 levels over the base against 3: 8x when linear, 64x
            // when each level walks the levels below it. A set per walk
            // visited 30 and 789 types for the declarations, 21 and 420
            // for the closures; each is one per level now.
            assert!(
                small > 0 && large <= 10 * small,
                "{name}: types visited at depth 7 and 28 over 4: {small} and {large}"
            );
        }
    });
}

/// `n` functions `bump0` .. that `main` calls, none inlined, each writing
/// a field through a `*mut` it is given.
fn pointer_writers(n: usize) -> String {
    let mut s = String::from("use std.meta.inline\n\nstruct Count:\n    v: i64\n\n");
    for i in 0..n {
        let _ = write!(
            s,
            "@inline(.Never)\nfn bump{i}(c: *mut Count) -> void:\n    c.v = c.v + {i}\n\n"
        );
    }
    s.push_str("pub fn main() -> void $ Console:\n    c := box(Count { v: 0 })\n");
    for i in 0..n {
        let _ = writeln!(s, "    bump{i}(c)");
    }
    s.push_str("    println(\"${c.v}\")\n");
    s
}

// Link: #3342, the link's loan decision put every access of every
// instance through one set of counted sources, to count an access once
// across a body's copies. Only a source body with another instance has
// copies: a lone instance's accesses are counted without the set.
#[test]
fn loan_counts_probe_the_source_set_only_for_copied_bodies() {
    on_test_stack(|| {
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let work = |n: usize| {
            let (out, probes) =
                hd_tir::work::count_loan_source_probes(|| compile(&pointer_writers(n), &goal));
            assert!(!out.diags.has_errors(), "{n}: {}", out.render());
            probes
        };
        work(1);
        let (small, large) = (work(8), work(32));
        assert_eq!(small, large, "source-set probes at 8 and 32 writers");
    });
}

// Emitter: #1989, a release of a newtype runs each layer's `Drop`, so the
// drop walk and `holds_drop` step through a value's newtype layers. Each
// level of a newtype nest is a newtype over the level below.
#[test]
fn newtype_nest_drop_walks_are_linear() {
    on_test_stack(|| {
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let work = |n: usize| {
            let (out, nodes) =
                hd_layout::work::count_member_layouts(|| compile(&newtype_nest(n), &goal));
            assert!(!out.diags.has_errors(), "{n}: {}", out.render());
            nodes
        };
        work(1);
        let base = work(2);
        let (small, large) = (work(5) - base, work(29) - base);
        assert!(
            small > 0 && large <= 11 * small,
            "member layouts and newtype layers at depth 5 and 29 over 2: {small} and {large}"
        );
    });
}

/// `n` struct declarations, each holding the next by value, over a
/// `!Copy` struct, with a function per level that moves a value of that
/// level's type: the ownership passes ask `Copy` of each level. With
/// `newtype`, each level is a newtype over the next instead.
fn declaration_chain(n: usize, newtype: bool) -> String {
    let mut s = String::from(
        "use std.meta.inline\n\nstruct Bottom:\n    id: i32\n\nimpl !Copy for Bottom\n\n",
    );
    for i in 0..n {
        let (next, inner) = if i + 1 < n {
            (format!("S{}", i + 1), format!("make{}()", i + 1))
        } else {
            ("Bottom".to_owned(), "Bottom { id: 1 }".to_owned())
        };
        let (decl, value) = if newtype {
            (format!("type S{i}({next})"), format!("S{i}({inner})"))
        } else {
            (
                format!("struct S{i}:\n    inner: {next}"),
                format!("S{i} {{ inner: {inner} }}"),
            )
        };
        let _ = write!(
            s,
            "{decl}\n\n@inline(.Never)\nfn keep{i}(x: S{i}) -> S{i}:\n    y := x\n    y\n\nfn make{i}() -> S{i}:\n    keep{i}({value})\n\n"
        );
    }
    s.push_str("pub fn main() -> void:\n    _ := make0()\n");
    s
}

// Ownership: #1990, the passes' `Copy` walk kept only the asked type's
// answer and stopped at 32 open types, answering "copies" past it. Each
// level of a declaration chain re-walked the chain below it up to the
// cap. Now one walk memoizes every type it enters for the run.
//
// #2002: a newtype holds its base (`types.newtype.holds`), so the same
// walk steps through each newtype layer to the `!Copy` base, once.
#[test]
fn ownership_copy_walk_enters_each_type_once() {
    for newtype in [false, true] {
        on_test_stack(move || {
            let goal = Goal::Program {
                entry: "main".into(),
            };
            let nodes = |n: usize| {
                let (out, nodes) = hd_types::work::count_type_nodes(|| {
                    compile(&declaration_chain(n, newtype), &goal)
                });
                assert!(!out.diags.has_errors(), "{n}: {}", out.render());
                nodes
            };
            nodes(1);
            let base = nodes(2);
            let (small, large) = (nodes(40) - base, nodes(400) - base);
            assert!(
                small > 0 && large <= 11 * small,
                "newtype {newtype}: type nodes at chain length 40 and 400 over 2: {small} and {large}"
            );
        });
    }
}

// Types: #1912, each level of a generic nest resolved its type
// `W^i[?int]` again, since only closed resolutions were kept across calls
// and the literal's variable stays unbound to the body's end: O(depth^2)
// nodes. Now an open resolution is kept with its few unbound variables,
// valid while they stay unbound roots.
#[test]
fn open_resolutions_walk_each_node_once_while_their_variables_stay_unbound() {
    on_test_stack(|| {
        let nodes = |n: usize| {
            let (out, nodes) =
                hd_types::work::count_resolve_nodes(|| compile(&generic_nest(n), &Goal::Analyze));
            assert!(!out.diags.has_errors(), "{n}: {}", out.render());
            nodes
        };
        // The first build also checks what the run's memo then keeps.
        nodes(0);
        let zero = nodes(0);
        // 30 stays below the instantiation depth limit of 32.
        let (small, large) = (nodes(3) - zero, nodes(30) - zero);
        // About five nodes a level, less a few the zero program also
        // walks: 10x the depth stays under 13x; the old walk took 47x.
        assert!(
            small > 0 && large <= 13 * small,
            "resolved nodes at depth 3 and 30: {small} and {large}"
        );
    });
}

/// #2062's shape: `n` modules in a chain, each with a test module, and
/// a top-level binding in the first, so every test group runs an init.
fn test_module_chain(n: usize) -> MemorySources {
    let mut src = MemorySources::default();
    src.insert("src/m0.hd", "base := +1\n\npub fn step0() -> i32: base\n");
    for i in 1..n {
        let p = i - 1;
        src.insert(
            &format!("src/m{i}.hd"),
            &format!("use pkg.m{p}.step{p}\n\npub fn step{i}() -> i32: step{p}() + 1\n"),
        );
    }
    for i in 0..n {
        src.insert(
            &format!("src/m{i}_test.hd"),
            &format!(
                "use pkg.m{i}.step{i}\nuse std.testing.assert_equal\n\nit(\"chain {i}\"):\n    assert_equal(step{i}(), {}, reason=\"counts up\")\n",
                i + 1
            ),
        );
    }
    src
}

#[test]
fn suspending_test_entry_roots_use_linear_membership_work() {
    on_test_stack(|| {
        let mut costs = Vec::new();
        for width in [100, 1_000] {
            let mut source = String::new();
            for i in 0..width {
                writeln!(source, "it(\"case {i}\"):\n    pass\n").unwrap();
            }
            let mut sources = MemorySources::default();
            sources.insert("main_test.hd", &source);
            let store = crate::warm_store();
            let host = hd_testkit::serial_host(&sources, &store);
            let (out, work) = hd_wasm::work::count_entry_roots(|| {
                build(
                    &host,
                    "app",
                    &Goal::Tests {
                        module: None,
                        filter: None,
                    },
                )
            });
            assert!(!out.diags.has_errors(), "{}", out.render());
            assert_eq!(out.tests.len(), width);
            wasmparser::Validator::new()
                .validate_all(out.wasm.as_deref().unwrap())
                .unwrap();
            eprintln!("{width} suspending cases: {work} entry-root work");
            assert!(work >= width as u64 * 2, "index and queries are counted");
            costs.push(work);
        }
        assert!(costs[1] <= costs[0] * 10);
    });
}

// Driver: #2064, the collect step found each extra root by a scan of the
// roots so far, and each init's instance by a scan of every init, so k
// test modules cost k^2 there. Roots and inits are now indexed once and
// each lookup is one probe.
#[test]
fn collect_roots_look_up_each_root_once() {
    on_test_stack(|| {
        let goal = Goal::Tests {
            module: None,
            filter: None,
        };
        let run = |n: usize| {
            let src = test_module_chain(n);
            // Its own store: both counted tests build test_module_chain at 20 and
            // 200, and a shared store's cache hit skips the work they count (main
            // red at 0f73c1cbe, run 43863426728: 0 and 0).
            let store = hd_cache::MemoryStore::default();
            let host = hd_testkit::serial_host(&src, &store);
            let (out, work) = hd_driver::work::count_root_lookups(|| build(&host, "app", &goal));
            assert!(!out.diags.has_errors(), "{n}: {}", out.render());
            assert_eq!(out.tests.len(), n, "{n}: one case per test module");
            work
        };
        let (small, large) = (run(20), run(200));
        assert!(
            small > 0 && large <= 10 * small + 100,
            "collect root lookups for 20 and 200 test modules: {small} and {large}"
        );
    });
}

// Driver and Wasm: #2063, each root module rebuilt the whole use graph's
// edges and components and ordered them again, and the test program
// listed every init each test module reaches, so k test modules cost k
// times the program there and k^2/2 init calls. The global init order is
// now built once per collect, and the program names each init once, in a
// unit graph `hd.test.init` walks.
#[test]
fn the_init_order_is_built_once_per_collect() {
    on_test_stack(|| {
        let goal = Goal::Tests {
            module: None,
            filter: None,
        };
        let run = |n: usize| {
            let src = init_module_chain(n);
            let store = crate::warm_store();
            let host = hd_testkit::serial_host(&src, &store);
            let (out, work) =
                hd_driver::work::count_init_order_steps(|| build(&host, "app", &goal));
            assert!(!out.diags.has_errors(), "{n}: {}", out.render());
            assert_eq!(out.tests.len(), n, "{n}: one case per test module");
            (work, out.wasm.map_or(0, |w| w.len()))
        };
        let ((small, small_size), (large, large_size)) = (run(20), run(200));
        assert!(
            small > 0 && large <= 10 * small + 100,
            "init order steps for 20 and 200 test modules: {small} and {large}"
        );
        assert!(
            small_size > 0 && large_size <= 10 * small_size,
            "test program bytes for 20 and 200 test modules: {small_size} and {large_size}"
        );
    });
}

// Wasm: #2063, `hd.test.init` marks the unit graph by a descending sweep
// over static memory (#2713), so a chain of 2,000 modules initializes in
// one call that nests none.
#[test]
fn a_deep_chain_of_modules_initializes_in_one_flat_call() {
    on_test_stack(|| {
        let n = 2_000;
        let mut main = format!(
            "use pkg.m{last}.step{last}\nuse std.testing.assert_equal\n\ntests:\n    it(\"deep\"):\n        assert_equal(step{last}(), +{n})\n",
            last = n - 1
        );
        main.push('\n');
        let mut p = hd_testkit::stages::Program::new(&main).expect("a program");
        p.files.push((
            "m0.hd".to_owned(),
            "base0 := +1\n\npub fn step0() -> i32: base0\n".to_owned(),
        ));
        for i in 1..n {
            let q = i - 1;
            p.files.push((
                format!("m{i}.hd"),
                format!("use pkg.m{q}.step{q}\n\nbase{i} := step{q}()\n\npub fn step{i}() -> i32: base{i} + 1\n"),
            ));
        }
        let out = hd_testkit::stages::tests(
            &p,
            hd_testkit::stages::Build::parse("tests").expect("a build"),
        );
        assert!(
            out.contains("deep: {\"status\":0,\"trapped\":false"),
            "{}",
            out.lines().rev().take(20).collect::<Vec<_>>().join("\n")
        );
    });
}

/// #2063's chain: `n` modules, each using the one before it and each with
/// a top-level binding, and a test module for each.
fn init_module_chain(n: usize) -> MemorySources {
    let mut src = MemorySources::default();
    src.insert("src/m0.hd", "base0 := +1\n\npub fn step0() -> i32: base0\n");
    for i in 1..n {
        let p = i - 1;
        src.insert(
            &format!("src/m{i}.hd"),
            &format!(
                "use pkg.m{p}.step{p}\n\nbase{i} := step{p}()\n\npub fn step{i}() -> i32: base{i} + 1\n"
            ),
        );
    }
    for i in 0..n {
        src.insert(
            &format!("src/m{i}_test.hd"),
            &format!(
                "use pkg.m{i}.step{i}\nuse std.testing.assert_equal\n\nit(\"chain {i}\"):\n    assert_equal(step{i}(), {}, reason=\"counts up\")\n",
                i + 1
            ),
        );
    }
    src
}

// Driver: a joined REPL build dealt its init order to its inputs by a
// pass over the whole order per input, so n inputs cost n^2 there. One
// pass now deals each init to its module's input.
#[test]
fn a_joined_repl_build_deals_its_inits_in_one_pass() {
    on_test_stack(|| {
        let run = |n: u32| {
            let mut src = MemorySources::named("repl-joined");
            for i in 1..=n {
                src.insert(&hd_project::repl_file(i), &format!("v{i} := +{i}\n"));
            }
            let session = hd_driver::Session::linked();
            let store = crate::warm_store();
            let host = hd_testkit::serial_host(&src, &store);
            let packages = hd_driver::Packages {
                session: Some(&session),
                inputs_from: Some(1),
                ..hd_driver::Packages::default()
            };
            let goal = Goal::ReplInput { input: n };
            let (out, work) = hd_driver::work::count_init_order_steps(|| {
                hd_driver::build_packages(&host, "app", &packages, &goal)
            });
            assert!(!out.diags.has_errors(), "{n}: {}", out.render());
            work
        };
        let (small, large) = (run(20), run(200));
        assert!(
            small > 0 && large <= 10 * small + 100,
            "init order steps for 20 and 200 joined inputs: {small} and {large}"
        );
    });
}

// Driver (#2841): a REPL session's next input is built alone, its
// earlier inputs read from the session. Each input used to build and own
// every earlier one again, keyed on the whole program's declarations, so
// input n checked and owned n modules and wrote their owned forms: the
// REPL's memory and cache grew with the square of its inputs.
#[test]
fn a_repl_input_builds_only_itself_however_many_inputs_came_before() {
    on_test_stack(|| {
        let mut src = MemorySources::named("repl-alone");
        let store = crate::warm_store();
        let mut session = hd_driver::Session::linked();
        // The modules checked and the bodies owned by each input's build.
        let mut work = Vec::new();
        for n in 1..=60_u32 {
            let text = if n % 2 == 1 {
                format!("w{n} := +{n}\n")
            } else {
                format!("w{} + 1\n", n - 1)
            };
            src.insert(&hd_project::repl_file(n), &text);
            let host = hd_testkit::serial_host(&src, &store);
            let packages = Packages {
                session: Some(&session),
                inputs_from: Some(n),
                ..Packages::default()
            };
            let mut out = build_packages(&host, "app", &packages, &Goal::ReplInput { input: n });
            assert!(!out.diags.has_errors(), "{n}: {}", out.render());
            let repl = |paths: &[String]| paths.iter().filter(|p| p.contains("$repl")).count();
            work.push((
                repl(&out.counters.modules_checked),
                repl(&out.counters.bodies_owned),
            ));
            session.add(out.session_added.take().expect("a linked input"));
        }
        // Each input checks and owns its own module's body only: at the
        // 60th input as at the 2nd.
        for (n, &(checked, owned)) in work.iter().enumerate().skip(1) {
            assert!(
                checked <= 1 && owned <= 1,
                "input {}: {checked} modules checked, {owned} bodies owned",
                n + 1
            );
        }
    });
}

// Driver (#3265): a run with a query (`hd lsp`, the REPL's Tab) answers it
// from the checks and stops before Collect, so it emits, links and adds to
// the session nothing; the same input built without a query still does.
#[test]
fn a_repl_input_built_for_a_query_emits_nothing() {
    on_test_stack(|| {
        let mut src = MemorySources::named("repl-query");
        let store = crate::warm_store();
        let mut session = hd_driver::Session::linked();
        src.insert(&hd_project::repl_file(1), "w1 := +1\n");
        src.insert(&hd_project::repl_file(2), "w1 + 1\n");
        let host = hd_testkit::serial_host(&src, &store);
        let run = |session: &hd_driver::Session, n: u32, query: Option<hd_driver::ide::Query>| {
            let packages = Packages {
                session: Some(session),
                inputs_from: Some(n),
                query,
                ..Packages::default()
            };
            let out = build_packages(&host, "app", &packages, &Goal::ReplInput { input: n });
            assert!(!out.diags.has_errors(), "{n}: {}", out.render());
            out
        };
        let mut first = run(&session, 1, None);
        session.add(first.session_added.take().expect("a linked input"));
        let query = hd_driver::ide::Query {
            file: hd_project::repl_file(2),
            offset: 1,
            ask: hd_driver::ide::Ask::Complete,
        };
        let asked = run(&session, 2, Some(query));
        assert!(asked.completion.is_some(), "the query is answered");
        assert!(asked.wasm.is_none(), "a query run links no program");
        assert!(
            asked.counters.units_emitted.is_empty(),
            "{:?}",
            asked.counters.units_emitted
        );
        assert!(asked.session_added.is_none(), "a query run adds no input");
        let built = run(&session, 2, None);
        assert!(built.wasm.is_some(), "the input still builds");
        assert!(built.session_added.is_some(), "and joins the session");
    });
}

// #2112: every local reference used to start another whole-body solve
// after each 64 owners. Match the scale metric's trait-items shape.
fn trait_item_cells(n: usize) -> String {
    let mut source = String::new();
    for i in 0..n {
        let _ = write!(
            source,
            "trait T{i}:\n    fn m{i}(&self) -> i32\n\nstruct S{i}:\n    a: i32\n\nimpl T{i} for S{i}:\n    fn m{i}(&self) -> i32: self.a\n\n"
        );
    }
    source.push_str("pub fn main() -> void $ Console:\n    let t = +0\n");
    for i in 0..n {
        let _ = write!(
            source,
            "    s{i} := S{i} {{ a: +1 }}\n    t = t + s{i}.m{i}()\n"
        );
    }
    source.push_str("    println(\"$t\")\n");
    source
}

#[test]
fn frame_cell_layout_probes_grow_linearly_with_locals() {
    on_test_stack(|| {
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let probes = |n| {
            let (out, probes) =
                hd_driver::work::count_layout_probes(|| compile(&trait_item_cells(n), &goal));
            assert!(!out.diags.has_errors(), "{n}: {}", out.render());
            probes
        };
        probes(1); // Warm std's bodies, as in the scale metric.
        let (small, large) = (probes(500), probes(2000));
        eprintln!("frame cell layout probes: 500={small}, 2000={large}");
        assert!(
            small > 0 && large <= 5 * small,
            "4x the locals must ask at most 5x the ownership questions: {small} -> {large}"
        );
    });
}

/// A borrowed aggregate's initializer writes directly into its frame slot:
/// increasing its width cannot add a scalar load/store round trip.
#[test]
fn borrowed_memory_local_emission_is_constant_at_two_widths()
-> Result<(), Box<dyn std::error::Error>> {
    use wasmparser::{BinaryReader, Name, NameSectionReader, Parser, Payload, TypeRef};
    let mut counts = Vec::new();
    for width in [32, 320] {
        let mut source = String::from("struct Big:\n");
        for field in 0..width {
            writeln!(source, "    f{field}: i32")?;
        }
        source.push_str("\nfn make(x: i32) -> Big:\n    Big { ");
        for field in 0..width {
            write!(source, "f{field}: x, ")?;
        }
        source.push_str("}\n\nfn borrowed(x: i32) -> string:\n    let value = make(x)\n    \"${value.f0}\"\n\npub fn main() -> void $ Console:\n    println(borrowed(+7))\n");
        let output = compile(
            &source,
            &Goal::Program {
                entry: "main".into(),
            },
        );
        assert!(!output.diags.has_errors(), "{}", output.render());
        let wasm = output.wasm.as_deref().ok_or("missing program")?;
        let mut imported = 0;
        let mut bodies = Vec::new();
        let mut target = None;
        for payload in Parser::new(0).parse_all(wasm) {
            match payload? {
                Payload::ImportSection(section) => {
                    for import in section.into_imports() {
                        imported += usize::from(matches!(import?.ty, TypeRef::Func(_)));
                    }
                }
                Payload::CodeSectionEntry(body) => bodies.push(body),
                Payload::CustomSection(section) if section.name() == "name" => {
                    for subsection in NameSectionReader::new(BinaryReader::new(
                        section.data(),
                        section.data_offset(),
                    )) {
                        if let Name::Function(map) = subsection? {
                            for entry in map {
                                let entry = entry?;
                                if entry.name.ends_with("/borrowed#0") {
                                    target = Some(entry.index as usize);
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        let target = target.ok_or("missing borrowed body")? - imported;
        counts.push(
            bodies[target]
                .get_operators_reader()?
                .into_iter()
                .collect::<Result<Vec<_>, _>>()?
                .len(),
        );
    }
    assert_eq!(
        counts[0], counts[1],
        "borrow width must not expand to leaves: {counts:?}"
    );
    Ok(())
}

// SIMD stage 4 (the SIMD record's Cost, git history at d07db5771): `simd_legalize` adds
// a fixed count of instructions per vector operation, `P * P` piece
// swizzles for `swizzle_dyn`: the body's count grows by the same amount
// with each operation.
#[test]
fn simd_legalize_adds_a_fixed_count_per_vector_operation() {
    on_test_stack(|| {
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let ops = "    x = x.swizzle_dyn(m)\n    total = total + x.reduce_min()\n";
        let build = |n: usize| {
            let source =
                include_str!("simd_legalize_scale.hd").replace("    # ops\n", &ops.repeat(n));
            let (out, work) = hd_layout::work::count_simd_inserts(|| compile(&source, &goal));
            assert!(!out.diags.has_errors(), "{n}: {}", out.render());
            work
        };
        let (one, ten, forty) = (build(1), build(10), build(40));
        let per = (forty - ten) / 30;
        eprintln!("simd_legalize: {one}, {ten}, {forty} instructions for 1, 10, 40 pairs");
        assert_eq!(forty - ten, 30 * per, "linear in the operations");
        assert_eq!(ten - one, 9 * per, "linear in the operations");
        // 4 pieces: 16 piece swizzles of a few instructions each, and the
        // reduction's 3 piece steps and 3 lane steps.
        assert!(
            per > 16 && per <= 16 * 12 + 64,
            "{per} instructions per pair of operations"
        );
    });
}

// Ownership: #2616, a trait-object coercion's ownership proof asks the
// body's use lists, built once, so the pass is linear in the coercions.
/// The issue's `gen.py N`: `n` boxed values coerced to `*dyn Shape`.
fn trait_object_coercions(n: usize) -> String {
    let mut s = String::from(
        "trait Shape:\n    fn area(&self) -> f64\n\nstruct Sq:\n    side: f64\nimpl Shape for Sq:\n    fn area(&self) -> f64: self.side * self.side\n\nfn use_it(s: *dyn Shape) -> f64: s.area()\n\nfn many() -> f64:\n    let mut t = 0.0\n",
    );
    for i in 0..n {
        let _ = writeln!(s, "    b{i} := box(Sq {{ side: {i}.0 }})");
        let _ = writeln!(s, "    t = t + use_it(b{i})");
    }
    s.push_str("    t\n\npub fn main() -> void $ Console:\n    println(many())\n");
    s
}

#[test]
fn trait_object_coercions_cost_linear_retain_planning() {
    let mut base = 0;
    for n in [500, 5000] {
        let (out, work) = hd_tir::work::count_retain_scan_work(|| {
            compile(
                &trait_object_coercions(n),
                &Goal::Program {
                    entry: "main".into(),
                },
            )
        });
        assert!(out.diags.is_empty(), "{n}: {}", out.render());
        if n == 500 {
            base = work;
        }
        assert!(
            base > 0 && work <= 10 * base + 100,
            "retain scan work for 500 and {n} coercions: {base}, {work}"
        );
    }
}

// Optimizer: #2688, the release scan for written heap objects walks a
// type's fields with a worklist, so a chain of N structs, each holding a
// `List` of the next, takes no native stack per level. Before, it
// recursed once per level and a release build overflowed the stack at
// 70,000 structs. A small thread stack overflows at a few thousand.
fn struct_chain_with_lists(n: usize) -> String {
    let mut out = String::new();
    for i in 0..n {
        let next = if i + 1 < n {
            format!("List[S{}]", i + 1)
        } else {
            "i32".to_string()
        };
        let _ = writeln!(out, "struct S{i}:\n    next: {next}\n");
    }
    out.push_str(
        "fn bump(x: &mut S0) -> void:\n    x.next = []\n\n\
         pub fn main() -> void $ Console:\n    let mut s = S0 { next: [] }\n    bump(&mut s)\n    println(1)\n",
    );
    out
}

#[test]
fn the_release_mutation_scan_takes_no_stack_per_field_level() {
    // #2688: preserve at least the original 70,000 levels per 2 MiB.
    // The recursive scan already overflowed 256 KiB at 6,000 levels.
    on_small_stack(|| {
        let mut src = MemorySources::default();
        src.insert("main.hd", &struct_chain_with_lists(10_000));
        let store = crate::warm_store();
        let host = hd_testkit::serial_host(&src, &store);
        let packages = hd_driver::Packages {
            level: hd_driver::OptLevel::Optimized,
            build_profile: hd_driver::BuildProfile::Release,
            ..hd_driver::Packages::default()
        };
        let out = hd_driver::build_packages(
            &host,
            "app",
            &packages,
            &Goal::Program {
                entry: "main".into(),
            },
        );
        assert!(!out.diags.has_errors(), "{}", out.render());
        assert!(out.wasm.is_some(), "links");
    });
}

fn compile_release(source: &str) -> Output {
    let mut src = MemorySources::default();
    src.insert("main.hd", source);
    let store = crate::warm_store();
    let host = hd_testkit::serial_host(&src, &store);
    let packages = hd_driver::Packages {
        level: hd_driver::OptLevel::Optimized,
        build_profile: hd_driver::BuildProfile::Release,
        ..hd_driver::Packages::default()
    };
    hd_driver::build_packages(
        &host,
        "app",
        &packages,
        &Goal::Program {
            entry: "main".into(),
        },
    )
}

// Ownership: #2683, forwarding a copy (`self := s`) reads only the
// instructions that name the local, not the whole body per store. Each
// `mk(s)` call below inlines to one such binding.
fn forwarded_copies(n: usize) -> String {
    let mut out = String::from(
        "fn mk(s: string) -> string:\n  s\n\nfn f(s: string) -> usize:\n  let mut t = 0\n",
    );
    for _ in 0..n {
        out.push_str("  t += mk(s).len()\n");
    }
    out.push_str("  t\n\npub fn main() -> void $ Console:\n  println(f(\"x\"))\n");
    out
}

#[test]
fn copy_forwarding_reads_each_local_s_own_uses() {
    on_test_stack(|| {
        compile_release(&forwarded_copies(2));
        let mut base = 0;
        for n in [1_000, 4_000] {
            let (out, work) =
                hd_tir::work::count_forward_use_work(|| compile_release(&forwarded_copies(n)));
            assert!(!out.diags.has_errors(), "{n}: {}", out.render());
            eprintln!("forward uses: {n} copies, {work} instructions read");
            if base == 0 {
                base = work;
            }
            assert!(
                base > 0 && work <= base * (n as u64 / 1_000) * 5 / 4,
                "forwarding reads for 1000 and {n}: {base}, {work}"
            );
        }
    });
}

// Ownership: #2686, the short-loan root search finds the one store of a
// local from the use census, not by scanning the body per local.
fn list_lookups(n: usize) -> String {
    let root =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/all/programs/pathological");
    let template =
        std::fs::read_to_string(root.join("list_lookups.hd")).expect("short-root template");
    let step = std::fs::read_to_string(root.join("list_lookup_step.hd")).expect("short-root step");
    template.replace("__LOOKUPS__", &step.repeat(n))
}

// This is deliberately a std module: ptr_ref is std-only and the guard
// measures its real HD lowering, not a constructed Rust IR instruction.
fn compile_short_root(source: &str) -> Output {
    let mut sources = hd_testkit::std_sources();
    sources.insert("rt_tests/stage_case.hd", source);
    let store = crate::warm_store();
    let host = hd_testkit::serial_host(&sources, &store);
    build_packages(
        &host,
        "std",
        &Packages {
            level: hd_driver::OptLevel::Optimized,
            build_profile: hd_driver::BuildProfile::Release,
            std_leaf: Some("rt_tests/stage_case.hd"),
            ..Packages::default()
        },
        &Goal::Program {
            entry: "rt_tests.stage_case".into(),
        },
    )
}

#[test]
fn short_loan_root_search_reads_a_local_s_sole_store_in_one_step() {
    on_test_stack(|| {
        compile_short_root(&list_lookups(2));
        let mut base = 0;
        for n in [250, 1_000] {
            let (out, work) =
                hd_tir::work::count_short_root_work(|| compile_short_root(&list_lookups(n)));
            assert!(!out.diags.has_errors(), "{n}: {}", out.render());
            eprintln!("short roots: {n} lookups, {work} instructions read");
            if base == 0 {
                base = work;
            }
            assert!(
                base > 0 && work <= base * (n as u64 / 250) * 5 / 4,
                "root search reads for 250 and {n}: {base}, {work}"
            );
        }
    });
}

/// #2684: emitting a whole-value `Drop` after a partial move reads the
/// moved parts of its value from a per-block index, not by copying and
/// scanning the block: `n` temporaries each moved from and dropped in one
/// body cost work linear in `n`.
#[test]
fn drop_after_partial_move_emission_is_linear_in_drops() {
    on_test_stack(|| {
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let work = |n: usize| {
            let s = include_str!("drop_partial_scale.hd")
                .replace("  # drops\n", &"  t += take(mk(s).a)\n".repeat(n));
            let (out, work) = hd_wasm::work::count_emission(|| compile(&s, &goal));
            assert!(!out.diags.has_errors(), "{n}: {}", out.render());
            work
        };
        let (small, large) = (work(400), work(1600));
        assert!(
            small > 0 && large <= 5 * small,
            "drop part reads at 400 and 1600 drops: {small} and {large}"
        );
    });
}

/// #2625: a user file is lexed once per run, not once by its skim and again
/// by its parse. What else the run lexes is the same at both sizes once the
/// shared store holds std's entries, so the bytes lexed grow by exactly
/// the bytes the file grew by.
#[test]
fn user_file_is_lexed_once_per_run() {
    /// The program with its one assignment line repeated `lines` times.
    fn straight(lines: usize) -> String {
        let program = include_str!("programs/lexed_once/main.hd");
        let line = "    a = a + b + a + b\n";
        // ruled out: a missing line; main.hd holds it once.
        let (head, tail) = program.split_once(line).expect("the repeated line");
        format!("{head}{}{tail}", line.repeat(lines))
    }
    let lexed = |lines| {
        let source = straight(lines);
        let (out, bytes) = hd_syntax::work::count_lexed_bytes(|| compile(&source, &Goal::Analyze));
        assert!(out.diags.is_empty(), "{lines}: {}", out.render());
        (source.len() as u64, bytes)
    };
    // The process's first build may parse std into the store.
    lexed(500);
    let (small_len, small) = lexed(500);
    let (large_len, large) = lexed(5000);
    assert!(
        small >= small_len,
        "the file is lexed: {small} of {small_len}"
    );
    assert_eq!(
        large - small,
        large_len - small_len,
        "bytes lexed grow once per source byte"
    );
}

/// A call chain `n` levels deep whose every level passes a new closure,
/// capturing the level's `fn` parameter and a counted string, to the
/// level below, which only calls it: each closure's environment may live
/// in its maker's frame (#2918). Each chain names its levels apart
/// (`c{n}_level{i}`): the builds share a warm store, and a level the same
/// in two chains would be owned once, by the first (#3342).
fn closure_env_chain(n: usize) -> String {
    let mut s = format!(
        "use std.meta.inline\n\n@inline(.Never)\nfn c{n}_level0(f: fn(i64) -> i64, label: string) -> i64:\n    f(i64(label.len()))\n",
    );
    for i in 1..=n {
        let _ = write!(
            s,
            "\n@inline(.Never)\nfn c{n}_level{i}(f: fn(i64) -> i64, label: string) -> i64:\n    c{n}_level{}(fn(y: i64) -> i64: f(y) + i64(label.len()), label) + 1\n",
            i - 1
        );
    }
    let _ = write!(
        s,
        "\npub fn main() -> void $ Console:\n    label := [\"a\", \"b\"].join(\"\")\n    println(c{n}_level{n}(fn(x: i64) -> i64: x + 1, label))\n"
    );
    s
}

// Ownership: #2918, a closure whose value only reaches calls that keep
// nothing keeps its environment in the frame. The plan reads each body's
// instructions a fixed number of times and solves at most 64 origins by
// a worklist, and the callees' summaries it asks are the ones the passes
// already compute bottom-up, so the work grows with the call graph.
#[test]
fn frame_environments_are_planned_in_work_linear_in_the_call_chain() {
    on_test_stack(|| {
        let work = |n: usize| {
            let (out, work) = hd_tir::work::count_frame_env_work(|| {
                build_at(&closure_env_chain(n), hd_driver::OptLevel::Optimized)
            });
            assert!(!out.diags.has_errors(), "chain {n}: {}", out.render());
            work
        };
        work(1);
        let base = work(2);
        let (small, large) = (work(10) - base, work(90) - base);
        assert!(
            small > 0 && large <= 11 * small,
            "frame environment work at 8 and 88 levels over 2: {small} and {large}"
        );
    });
}

/// Repeating one call adds ownership queries, but only the first query
/// per body may bind the implementation's arguments (#3345).
#[test]
fn ownership_resolves_a_repeated_trait_call_once_per_body() {
    on_test_stack(|| {
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let measure = |n| {
            let source = include_str!("ownership_targets.hd")
                .replace("    # calls\n", &"    t = t + s.m()\n".repeat(n));
            let (out, probes, misses) = hd_driver::work::count_targets(|| compile(&source, &goal));
            assert!(!out.diags.has_errors(), "{n}: {}", out.render());
            eprintln!("{n} statements: {probes} probes, {misses} resolutions");
            (probes, misses)
        };
        measure(1);
        let (small, first) = measure(10);
        let (large, second) = measure(1000);
        assert!(small >= 10 && large >= 1000 && large <= 100 * small);
        assert_eq!((first, second), (1, 1));
    });
}

/// A program's positions find an item's module with one probe of their
/// module index, however many modules it has (#3342): at 8 and at 32
/// modules, naming each module's function costs at most two probes
/// (its module, then its package's root module).
#[test]
fn positions_find_an_items_module_in_a_probe_or_two() {
    for n in [8, 32] {
        let mut src = MemorySources::default();
        let mut main = String::new();
        for k in 0..n {
            let mut module = String::new();
            let _ = writeln!(module, "pub fn f{k}() -> i32:");
            let _ = writeln!(module, "    {k}");
            src.insert(&format!("m{k}.hd"), &module);
            let _ = writeln!(main, "use pkg.m{k}.{{f{k}}}");
        }
        main += "pub fn main() -> void $ Console:\n";
        for k in 0..n {
            let _ = writeln!(main, "    println(f{k}())");
        }
        src.insert("main.hd", &main);
        let store = hd_cache::MemoryStore::default();
        let host = hd_testkit::serial_host(&src, &store);
        let goal = Goal::Program {
            entry: "main".into(),
        };
        let out = build_packages(&host, "own", &Packages::default(), &goal);
        assert!(out.wasm.is_some(), "{}", out.render());
        let mut pool = hd_driver::PositionPool::default();
        let positions = out.positions(&mut pool);
        let (names, probes) = hd_driver::work::count_position_module_probes(|| {
            (0..n)
                .map(|k| positions.name(&format!("own/m{k}/f{k}")))
                .collect::<Vec<_>>()
        });
        assert_eq!(
            names[n - 1],
            format!("own.m{}.f{}", n - 1, n - 1),
            "n = {n}"
        );
        assert!(probes <= 2 * n as u64, "n = {n}: {probes} probes");
    }
}
