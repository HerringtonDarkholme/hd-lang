//! Count regex construction and lazy search work without production counters.
use hd_driver::{Executor, Goal, Host, NoClock, Packages, build_packages};
use hd_sched::SerialOrder;

#[test]
fn a_pattern_applied_ten_thousand_times_compiles_once() -> Result<(), String> {
    let regex = include_str!("../../../../lib/std/regex.hd");
    let site = "    pub fn new(pattern: string) -> Result[Regex, RegexError]:\n";
    assert_eq!(regex.matches(site).count(), 1, "one constructor entry");
    let instrumented = regex
        .replacen(
            "impl Regex:",
            "let pattern_compile_count: usize = 0\n\nimpl Regex:",
            1,
        )
        .replace(site, &format!("{site}        pattern_compile_count += 1\n"))
        + "\npub fn pattern_compiles() -> usize: pattern_compile_count\n";
    run_instrumented_regex(
        &instrumented,
        "validate_pattern",
        include_str!("validate_pattern.hd"),
        b"pattern compiled once\n",
    )
}

#[test]
fn lazy_regex_prefixes_search_two_matches_at_both_haystack_sizes() -> Result<(), String> {
    let regex = include_str!("../../../../lib/std/regex.hd");
    // Count the actual shared search entry points and capture materializations;
    // an eager constructor would increment these before consuming any prefix.
    let hooks = [
        (
            "fn advance(vm: &mut Vm) -> bool:\n",
            "    lazy_advances += 1\n",
        ),
        (
            "fn locate(vm: &mut Vm, from: usize) -> bool:\n",
            "    lazy_searches += 1\n",
        ),
        (
            "    fn groups(&self, names: List[string]) -> Captures:\n",
            "        lazy_groups += 1\n",
        ),
    ];
    let counters = "let lazy_advances: usize = 0\nlet lazy_searches: usize = 0\nlet lazy_groups: usize = 0\n\n";
    let mut instrumented = regex.replacen("impl Regex:", &format!("{counters}impl Regex:"), 1);
    for (hook, counter) in hooks {
        assert_eq!(
            instrumented.matches(hook).count(),
            1,
            "one counter site: {hook}"
        );
        instrumented = instrumented.replacen(hook, &format!("{hook}{counter}"), 1);
    }
    instrumented += "\npub fn lazy_work() -> (usize, usize, usize): (lazy_advances, lazy_searches, lazy_groups)\n";
    instrumented += "\npub fn reset_lazy_work() -> void:\n    lazy_advances = 0\n    lazy_searches = 0\n    lazy_groups = 0\n";
    run_instrumented_regex(
        &instrumented,
        "regex_lazy_work",
        include_str!("regex_lazy_work.hd"),
        b"lazy regex prefix work is flat\n",
    )
}

fn run_instrumented_regex(
    instrumented: &str,
    name: &str,
    program: &str,
    expected: &[u8],
) -> Result<(), String> {
    let file = format!("rt_tests/{name}.hd");
    let entry = format!("rt_tests.{name}");
    let mut sources = hd_testkit::std_sources();
    sources.insert("regex.hd", instrumented);
    sources.insert(&file, program);
    let store = crate::warm_store();
    let host = Host {
        std: hd_testkit::std_library(),
        sources: &sources,
        store: &store,
        render_tir: &[],
        clock: &NoClock,
        executor: Executor::Serial(SerialOrder::Priority),
    };
    for level in [hd_driver::OptLevel::Dev, hd_driver::OptLevel::Optimized] {
        let out = build_packages(
            &host,
            "std",
            &Packages {
                level,
                build_profile: hd_driver::BuildProfile::Checked,
                std_leaf: Some(&file),
                ..Packages::default()
            },
            &Goal::Program {
                entry: entry.clone(),
            },
        );
        if out.diags.has_errors() {
            return Err(out.render());
        }
        let path =
            hd_testkit::Scratch::unmade(env!("CARGO_TARGET_TMPDIR"), &format!("{name}.wasm"));
        std::fs::write(&path, out.wasm.ok_or("no regex test module")?)
            .map_err(|e| e.to_string())?;
        // cost: one Node process for each of two fixed pipelines; guest counters measure the work.
        let ran = hd_testkit::node::command()
            .arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../host/run.ts"))
            .arg(&path)
            .output()
            .map_err(|e| e.to_string())?;
        assert!(
            ran.status.success(),
            "{}{}",
            String::from_utf8_lossy(&ran.stdout),
            String::from_utf8_lossy(&ran.stderr)
        );
        assert_eq!(ran.stdout, expected);
    }
    Ok(())
}
