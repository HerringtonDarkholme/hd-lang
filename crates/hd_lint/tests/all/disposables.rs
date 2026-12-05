use super::checked;
use hd_cache::MemoryStore;
use hd_diag::Code;
use hd_driver::Executor;
use hd_lint::Policy;
use hd_sched::SerialOrder;

const CHAIN: &str = include_str!("programs/disposable_chain.hd");

/// `cli.lint.unbound-disposable.registered`: the CLI case's bindings that
/// a `using` or `using!` registration owns, synchronous and suspending,
/// lint clean; each line marked `# warns` holds the one new owner.
#[test]
fn registered_bindings_are_no_new_owners() {
    let source = include_str!(
        "../../../../spec/conformance/cli/lint-unbound-disposable-registered/src/main.hd"
    );
    let out = checked(
        source,
        &MemoryStore::default(),
        true,
        Executor::Serial(SerialOrder::Priority),
    );
    assert!(!out.diags.has_errors(), "{}", out.render());
    let findings = Policy::default().apply(&out.analysis_diags);
    let line = |lo: u32| source[..lo as usize].matches('\n').count() + 1;
    let found: Vec<usize> = (0..findings.len())
        .filter(|&i| findings.code[i] == Code::UnboundDisposable)
        .map(|i| line(findings.primary[i].lo))
        .collect();
    let marked: Vec<usize> = (source.lines().enumerate())
        .filter(|(_, text)| !text.trim_start().starts_with('#') && text.ends_with("# warns"))
        .map(|(i, _)| i + 1)
        .collect();
    assert_eq!(marked.len(), 8);
    assert_eq!(found, marked, "{}", out.render());
}

/// A body of `n` aliases of a registered binding and `n - 1` fresh ones:
/// the provenance visits each value and edge a bounded number of times,
/// so ten times the bindings is ten times the work.
#[test]
fn cleanup_provenance_is_linear_in_the_body() {
    let (head, rest) = CHAIN.split_once("    # link\n").unwrap();
    let (link, tail) = rest.split_once("    # end\n").unwrap();
    let program = |n: usize| {
        let mut s = head.to_owned();
        for i in 1..n {
            let at = link.replace("alias_0", &format!("alias_{}", i - 1));
            s.push_str(&at.replace("_next", &format!("_{i}")));
        }
        s + &tail.replace("_next", &format!("_{}", n - 1))
    };
    let run = |n: usize| {
        let source = program(n);
        let (out, work) = hd_check::work::count_cleanup_provenance(|| {
            checked(
                &source,
                &MemoryStore::default(),
                true,
                Executor::Serial(SerialOrder::Priority),
            )
        });
        assert!(!out.diags.has_errors(), "{}", out.render());
        let findings = Policy::default().apply(&out.analysis_diags);
        let unbound = (findings.code.iter())
            .filter(|&&c| c == Code::UnboundDisposable)
            .count();
        assert_eq!(unbound, n - 1, "{}", out.render());
        work
    };
    let (small, large) = (run(20), run(200));
    assert!(small > 0);
    assert!(
        large <= small * 11,
        "work {small} at 20 bindings, {large} at 200"
    );
}
