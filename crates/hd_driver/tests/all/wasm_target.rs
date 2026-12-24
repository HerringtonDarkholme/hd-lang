//! The Wasm target is one parameter of a build (`types.usize.targets`):
//! the run's type pool carries it to const evaluation, literal and pattern
//! ranges, and its name is in the toolchain key, so a Wasm64 check is never
//! served a Wasm32 result from the same store.
use hd_base::SliceSort as _;
use hd_driver::{Goal, Packages, WasmTarget, build_packages};

fn codes(store: &hd_cache::MemoryStore, target: WasmTarget) -> Vec<String> {
    let mut sources = hd_project::MemorySources::default();
    sources.insert("main.hd", include_str!("programs/wasm_target/widths.hd"));
    let host = hd_testkit::serial_host(&sources, store);
    let packages = Packages {
        wasm_target: target,
        ..Packages::default()
    };
    let out = build_packages(&host, "app", &packages, &Goal::Analyze);
    let mut codes: Vec<String> = out
        .render()
        .lines()
        .filter_map(|line| line.split(": ").nth(2).map(str::to_owned))
        .collect();
    codes.sort_stable();
    codes
}

#[test]
fn usize_values_past_u32_fit_only_on_wasm64() {
    let store = hd_cache::MemoryStore::default();
    let narrow = codes(&store, WasmTarget::Wasm32);
    assert_eq!(
        narrow,
        [
            "const-evaluation-failed",
            "const-evaluation-failed",
            "integer-literal-range",
            "integer-literal-range",
            "unreachable-match-arm",
        ],
        "each value past 2^32 - 1 is out of a Wasm32 usize's range"
    );
    // The same store: a Wasm64 build keys its own entries.
    assert_eq!(codes(&store, WasmTarget::Wasm64), Vec::<String>::new());
    assert_eq!(codes(&store, WasmTarget::Wasm32), narrow);
}

/// The first validation error of each function of a Wasm64 module, by
/// name, and the module-level error, if any: every one at once, where
/// Wasmtime reports only the first.
fn invalid_functions(wasm: &[u8]) -> Vec<String> {
    use wasmparser::{FuncValidatorAllocations, Parser, Payload, Validator, WasmFeatures};
    let mut names = hd_base::HashMap::default();
    for payload in Parser::new(0).parse_all(wasm).flatten() {
        if let Payload::CustomSection(c) = payload
            && let wasmparser::KnownCustom::Name(r) = c.as_known()
        {
            for n in r.into_iter().flatten() {
                if let wasmparser::Name::Function(m) = n {
                    names.extend(
                        m.into_iter()
                            .flatten()
                            .map(|f| (f.index, f.name.to_owned())),
                    );
                }
            }
        }
    }
    let mut validator = Validator::new_with_features(WasmFeatures::all());
    let mut errors = Vec::new();
    let mut index = 0;
    for payload in Parser::new(0).parse_all(wasm) {
        let payload = match payload {
            Ok(p) => p,
            Err(e) => {
                errors.push(format!("parse: {e}"));
                break;
            }
        };
        if let Payload::ImportSection(s) = &payload {
            let funcs = s.clone().into_imports().flatten();
            let funcs = funcs.filter(|i| matches!(i.ty, wasmparser::TypeRef::Func(_)));
            index = u32::try_from(funcs.count()).unwrap_or(u32::MAX);
        }
        if let Payload::CodeSectionEntry(body) = &payload {
            let name = names.get(&index).cloned().unwrap_or_default();
            index += 1;
            match validator.code_section_entry(body) {
                Ok(func) => {
                    let mut v = func.into_validator(FuncValidatorAllocations::default());
                    if let Err(e) = v.validate(body) {
                        errors.push(format!("{name}: {e}"));
                    }
                }
                Err(e) => errors.push(format!("{name}: {e}")),
            }
            continue;
        }
        if let Err(e) = validator.payload(&payload) {
            errors.push(format!("module: {e}"));
            break;
        }
    }
    errors
}

/// Builds `src` as module `main` of package `app` for Wasm64 at `level`
/// toward `goal`, and gives its module's invalid functions; with
/// `HD_WASM64_DUMP` set, writes the module there as `{name}-{level}.wasm`.
fn wasm64_errors(name: &str, src: &str, level: hd_driver::OptLevel, goal: &Goal) -> Vec<String> {
    let mut sources = hd_project::MemorySources::default();
    sources.insert("main.hd", src);
    let store = crate::warm_store();
    let host = hd_testkit::serial_host(&sources, &store);
    // A fixture's runtime profile, as the conformance runner passes it.
    let profile = src
        .lines()
        .find_map(|l| l.strip_prefix("# fixture-runtime-profile:"))
        .and_then(|name| hd_testkit::profile_traits(name.trim(), "app.main"));
    let packages = Packages {
        wasm_target: WasmTarget::Wasm64,
        level,
        profile,
        // `HD_WASM64_CHECKED=1` builds with the checked runtime.
        checked: std::env::var("HD_WASM64_CHECKED").is_ok_and(|v| v == "1"),
        ..Packages::default()
    };
    let mut out = build_packages(&host, "app", &packages, goal);
    if out.wasm.is_none() && !out.diags.has_errors() {
        // A fixture with no test case is a program.
        let main = Goal::Program {
            entry: "main".into(),
        };
        out = build_packages(&host, "app", &packages, &main);
    }
    if out.diags.has_errors() {
        return vec![format!("{name}: does not build: {}", out.render())];
    }
    let wasm = out.wasm.expect("wasm");
    if let Ok(dir) = std::env::var("HD_WASM64_DUMP") {
        let _ = std::fs::write(format!("{dir}/{name}-{level:?}.wasm"), &wasm);
    }
    invalid_functions(&wasm)
        .into_iter()
        .map(|e| format!("{name} {level:?}: {e}"))
        .collect()
}

/// A Wasm64 program's module is valid: its heap is a memory64, and every
/// address, global and runtime helper has the address class.
#[test]
fn a_wasm64_hello_world_validates() {
    let goal = Goal::Program {
        entry: "main".into(),
    };
    let src = include_str!("programs/wasm_target/hello.hd");
    let errors: Vec<String> = [hd_driver::OptLevel::Dev, hd_driver::OptLevel::Optimized]
        .into_iter()
        .flat_map(|level| wasm64_errors("hello", src, level, &goal))
        .collect();
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

/// Each Wasm64 conformance fixture's test program validates, at both
/// levels: the std code and the test runtime they reach.
#[test]
fn the_wasm64_fixtures_test_programs_validate() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../spec/conformance/");
    let goal = Goal::Tests {
        module: None,
        filter: None,
    };
    let mut errors = Vec::new();
    // `HD_WASM64_FIXTURES` adds comma-separated fixture paths to check.
    let extra = std::env::var("HD_WASM64_FIXTURES").unwrap_or_default();
    let mut paths = vec![
        "lang/types/primitive-types/usize-width-wasm64.hd",
        "lang/types/numeric-conversions/usize-width-u64.hd",
        "std/num/integer-parsing/num-parse-usize-wasm64.hd",
        // Suspension: frames, wakers, a race, a shielded host drive, a
        // property test's prop_case; and a supertrait's vtable step.
        "lang/types/numeric-conversions/integer-display-every-width.hd",
        "lang/control-flow/using-bindings/using-race-loser-disposes.hd",
        "lang/control-flow/using-bindings/host-drive-slot-shielded-await.hd",
        "lang/control-flow/using-bindings/using-trait-value-dispose-waits.hd",
        "std/text/more-string-methods/a-supertrait-bound-at-a-trait-value-reads-the-parent-vtable.hd",
        // A returned loan's reset, a large value's copy length, a cold
        // frame's held referent and its null frame argument, a niche
        // switch on an address, `abandon`, a fact's label and a line end.
        "lang/references/local-references/through-pointer/alias-write-under-returned-loan.hd",
        "lang/references/identity/constant-size-reference-allocation.hd",
        "lang/references/conversions/cold-frame-keeps-conditional-reference-objects.hd",
        "lang/references/writing-through-a-reference/suspension-writes-through-two-references.hd",
        "lang/references/moves/a-part-moves-while-another-part-is-read-on.hd",
        "lang/references/dependent-results/conflicts-through-aliases/alias-write-after-abandoned-call-result-loan-passes.hd",
        "lang/annotations/typed-derivation/facts/structure-facts-arrive-in-source-order-per-derivation.hd",
        "lang/expressions/primary-expressions/write-line-suspending-call-argument.hd",
        // A vector `load`, `load_str` and `store` at a `usize` offset, a
        // lane index, `count`, `first_n` and `first_set`, and base64's
        // vector decoder.
        "std/simd/memory/simd-load-str-reads-bytes.hd",
        "std/simd/memory/simd-store-writes-the-lanes-in-place.hd",
        "std/simd/memory/simd-load-past-the-end-panics.hd",
        "std/simd/masks/simd-mask-any-all-count-and-first-set.hd",
        "std/simd/masks/simd-mask-first-n-counts-from-lane-0.hd",
        "std/simd/lanes/simd-with-lane-past-the-count-panics.hd",
        "std/encoding/base64/encoding-base64-vectors.hd",
        // A thread's shared memory64 heap, its block's address words, its
        // start, its spawn and the watch of its end; a step's root table
        // and its foreign-provider walk; an async mutex's waiter nodes.
        "std/thread/coverage/spawn-runs-a-send-closure-and-returns-a-typed-handle.hd",
        "std/thread/coverage/cancelling-background-does-not-wait-for-a-blocked-thread.hd",
        "std/durable/steps/a-step-returns-its-bodys-value.hd",
        "std/sync/async-mutex/a-cancelled-waiter-leaves-the-line.hd",
    ];
    paths.extend(extra.split(',').filter(|p| !p.is_empty()));
    for path in paths {
        let src = std::fs::read_to_string(format!("{root}{path}")).expect("fixture");
        let name = path
            .rsplit('/')
            .next()
            .unwrap_or(path)
            .trim_end_matches(".hd");
        for level in [hd_driver::OptLevel::Dev, hd_driver::OptLevel::Optimized] {
            errors.extend(wasm64_errors(name, &src, level, &goal));
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}
