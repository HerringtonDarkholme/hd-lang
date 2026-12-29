//! The longest test here, apart from the other session tests: tests start in
//! the order of their names, and the others fill the cores while it runs.

use hd_run::Outcome;
use hd_run_wasmtime::internals::SessionExt;

use crate::session_tests::{repl, text, with_session};

/// Old input code is bounded by live execution state, rather than by the
/// number of inputs. The binding is deliberately outside the base module:
/// it must survive reclamation of its defining instance as a host global.
#[test]
fn completed_execution_epochs_do_not_accumulate_in_a_long_session() {
    with_session(|session, io| {
        let mut repl = repl(session);
        // Prime the binding helper too: a module that defines reusable
        // code correctly survives, unlike the next binding-only epoch.
        for input in ["+0\n", "let primer = +0\n"] {
            assert_eq!(repl.input(input), Outcome::Exit(0), "{}", text(&io.err));
        }
        text(&io.out);
        let primed = repl.session.retention();
        assert!(primed.is_ok(), "primed retention: {primed:?}");
        assert_eq!(
            repl.input("let total = +0\n"),
            Outcome::Exit(0),
            "{}",
            text(&io.err)
        );
        let binding = repl.session.retention();
        assert!(binding.is_ok(), "binding retention: {binding:?}");
        assert_eq!(
            binding.unwrap_or_default().kept_modules,
            primed.unwrap_or_default().kept_modules,
            "the binding epoch must be reclaimable"
        );
        let mut first_budget = None;
        let mut peak_instances = 0;
        for input in 1..=1000 {
            assert_eq!(
                repl.input("total += +1\n"),
                Outcome::Exit(0),
                "{}",
                text(&io.err)
            );
            let held = repl.session.retention();
            assert!(
                held.is_ok(),
                "session retention after input {input}: {held:?}"
            );
            let held = held.unwrap_or_default();
            assert_eq!(
                held.shared_extensions, 0,
                "extension pinned outside the Store: {held:?}"
            );
            assert!(
                held.dead_bytes < held.live_bytes,
                "overdue compaction: {held:?}"
            );
            assert!(held.minimum_module_bytes > 0, "{held:?}");
            let budget = held.kept_modules + held.live_bytes.div_ceil(held.minimum_module_bytes);
            assert!(held.instances <= budget, "input {input}: {held:?}");
            assert_eq!(held.instances, held.modules, "input {input}: {held:?}");
            peak_instances = peak_instances.max(held.instances);
            // The first with what a compaction keeps of the memories.
            if held.compactions > 0 {
                first_budget.get_or_insert(budget);
            }
            if input == 1000 {
                assert!(held.compactions > 0, "no Store was reclaimed: {held:?}");
                assert!(
                    held.snapshot_bytes < held.live_bytes,
                    "not sparse: {held:?}"
                );
                assert!(
                    first_budget.is_some_and(|first| peak_instances <= first),
                    "retention grew with input count: first={first_budget:?}, peak={peak_instances}, {held:?}"
                );
            }
        }
        assert_eq!(repl.input("total\n"), Outcome::Exit(0), "{}", text(&io.err));
        assert_eq!(text(&io.out), "1000 : i32\n");
        assert_eq!(text(&io.err), "");
    });
}
