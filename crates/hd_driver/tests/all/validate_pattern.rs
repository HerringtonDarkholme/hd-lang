//! Count regex construction, lazy search work and fact lookups without
//! production counters.
use hd_driver::{Goal, Packages, build_packages};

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
    run_instrumented(
        "regex.hd",
        &instrumented,
        "validate_pattern",
        include_str!("validate_pattern.hd"),
        b"pattern compiled once\n",
        false,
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
            "    fn groups(&self, names: &List[string]) -> Captures:\n",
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
    instrumented += include_str!("regex_lazy_counters.hd");
    run_instrumented(
        "regex.hd",
        &instrumented,
        "regex_lazy_work",
        include_str!("regex_lazy_work.hd"),
        b"lazy regex prefix work is flat\n",
        false,
    )
}

/// Counted by the checked allocator (`std.rt.checked.allocated`), so the
/// regex source needs no counter of its own.
#[test]
#[ignore = "#3125: anchored captures allocate instead of reusing slots"]
fn regex_calls_allocate_the_same_at_both_text_sizes() -> Result<(), String> {
    run_instrumented(
        "regex.hd",
        include_str!("../../../../lib/std/regex.hd"),
        "regex_call_allocations",
        include_str!("regex_call_allocations.hd"),
        b"regex call allocations are flat\n",
        true,
    )
}

/// Counts each member fact lookup, the cost of a validated member: one
/// lookup per rule type up to the member's last, none for a member without
/// facts, and the same per record at n and 10n records.
#[test]
fn fact_lookups_stop_at_a_members_last_rule_type() -> Result<(), String> {
    let validate = include_str!("../../../../lib/std/validate.hd");
    // Each rule type's lookup is one `run_fact` call.
    let site = "    # cost: one linear scan per existing rule kind (14 kinds), no clones or allocations.\n";
    assert_eq!(validate.matches(site).count(), 1, "one rule lookup");
    let counter = include_str!("validate_fact_counter.hd");
    let anchor = "fn run_fact[";
    assert_eq!(validate.matches(anchor).count(), 1, "one lookup function");
    let instrumented = validate
        .replacen(anchor, &format!("{counter}{anchor}"), 1)
        .replace(site, &format!("{site}    fact_lookup_count += 1\n"));
    run_instrumented(
        "validate.hd",
        &instrumented,
        "validate_fact_lookups",
        include_str!("validate_fact_lookups.hd"),
        b"fact lookups stop at the last rule type\n",
        false,
    )
}

fn run_instrumented(
    std_file: &str,
    instrumented: &str,
    name: &str,
    program: &str,
    expected: &[u8],
    checked: bool,
) -> Result<(), String> {
    let file = format!("rt_tests/{name}.hd");
    let entry = format!("rt_tests.{name}");
    let mut sources = hd_testkit::std_sources();
    sources.insert(std_file, instrumented);
    sources.insert(&file, program);
    let store = crate::warm_store();
    let host = hd_testkit::serial_host(&sources, &store);
    for level in [hd_driver::OptLevel::Dev, hd_driver::OptLevel::Optimized] {
        let out = build_packages(
            &host,
            "std",
            &Packages {
                level,
                build_profile: hd_driver::BuildProfile::Checked,
                checked,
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
        std::fs::write(&path, out.wasm.ok_or("no instrumented test module")?)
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
