#![cfg(feature = "analysis")]

use std::sync::Mutex;

use hd_base::{Hash128, Span};
use hd_cache::{CacheStore, EntryKind, LAYOUT_VERSION, MemoryStore, encode_entry};
use hd_diag::{Code, DiagBuf, FixSafety, Severity};
use hd_driver::analysis::{AnalysisSink, Module, Requests};
use hd_driver::{
    Dependency, Executor, Goal, Host, Packages, build_packages, build_packages_with_analysis,
};
use hd_project::MemorySources;
use hd_resolve::Src;
use hd_sched::SerialOrder;
use hd_syntax::Decl;

/// Records each hook call, and reports each public declaration's name with
/// a label and a fix, so cached findings carry every part.
struct Recorder {
    events: Mutex<Vec<String>>,
    requests: Requests,
    identity: Hash128,
    /// Why the module hook fails, when it does.
    fails: Option<&'static str>,
}

impl Recorder {
    fn new(requests: Requests) -> Self {
        Self {
            events: Mutex::default(),
            requests,
            identity: Hash128(0),
            fails: None,
        }
    }

    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.events.lock().unwrap())
    }
}

impl AnalysisSink for Recorder {
    fn requests(&self) -> Requests {
        self.requests
    }

    fn identity(&self) -> Hash128 {
        self.identity
    }

    fn diagnostic_code(&self, name: &str) -> Option<Code> {
        (name == Code::MixedScriptIdentifier.as_str()).then_some(Code::MixedScriptIdentifier)
    }

    fn module(&self, module: &Module<'_>, out: &mut DiagBuf) -> Result<(), String> {
        let src = module.src;
        for node in src.root().descendants() {
            let Some(decl) = Decl::cast(node) else {
                continue;
            };
            if src.is_pub(node)
                && let Some(name) = decl.name(&src.parse.tokens)
            {
                let span = src.token_span(name);
                out.push(
                    Code::MixedScriptIdentifier,
                    Severity::Warning,
                    span,
                    "synthetic analysis finding",
                    None,
                );
                out.add_fix("rename it", FixSafety::Exact, &[(span, "entry")]);
            }
        }
        self.events
            .lock()
            .unwrap()
            .push(format!("module:{}", module.path));
        self.fails.map_or(Ok(()), |why| Err(why.to_owned()))
    }

    fn fetched_debug(
        &self,
        package: &str,
        span: Span,
        src: Src<'_>,
        out: &mut DiagBuf,
    ) -> Result<(), String> {
        let reference = &src.text[span.lo as usize..span.hi as usize];
        assert!(reference.starts_with("dbg"), "{reference}");
        out.push(
            Code::DbgInDependency,
            Severity::Warning,
            span,
            "synthetic fetched debug finding",
            None,
        );
        self.events
            .lock()
            .unwrap()
            .push(format!("fetched-debug:{package}:{reference}"));
        Ok(())
    }
}

fn run(store: &MemoryStore, source: &str, sink: Option<&dyn AnalysisSink>) -> hd_driver::Output {
    let mut sources = MemorySources::default();
    sources.insert("main.hd", source);
    let host = hd_testkit::serial_host(&sources, store);
    build_packages_with_analysis(&host, "app", &Packages::default(), &Goal::Analyze, sink)
}

/// Shows what each checked view answers.
#[derive(Default)]
struct TypedRecorder {
    events: Mutex<Vec<String>>,
}

impl TypedRecorder {
    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.events.lock().unwrap())
    }
}

impl AnalysisSink for TypedRecorder {
    fn requests(&self) -> Requests {
        Requests::CHECKED
    }

    fn identity(&self) -> Hash128 {
        Hash128(0)
    }

    fn diagnostic_code(&self, _: &str) -> Option<Code> {
        None
    }

    fn module(&self, module: &Module<'_>, _: &mut DiagBuf) -> Result<(), String> {
        let src = module.src;
        let text = |node| {
            let span = src.span(src.parse.tree.node(node));
            &src.text[span.lo as usize..span.hi as usize]
        };
        let facts = module.facts.expect("the recorder requests checked facts");
        let mut events = self.events.lock().unwrap();
        assert!(!facts.all_uses);
        for u in &facts.uses {
            events.push(format!(
                "use:{}",
                &src.text[u.span.lo as usize..u.span.hi as usize]
            ));
        }
        for comparison in &facts.comparisons {
            events.push(format!(
                "comparison:{}:{:?}:{:?}",
                text(comparison.node),
                comparison.left,
                comparison.right
            ));
        }
        for binding in &facts.bindings {
            events.push(format!(
                "binding:{}:{}:{}",
                text(binding.node),
                binding.read,
                binding.mutability.as_ref().is_some_and(|fact| {
                    fact.primitive && !fact.address_taken && text(fact.pattern).starts_with("mut ")
                })
            ));
        }
        for &statement in &facts.unreachable {
            events.push(format!("unreachable:{}", text(statement)));
        }
        for write in &facts.parameter_writes {
            events.push(format!(
                "parameter-write:{}:{}",
                text(write.parameter),
                text(write.write)
            ));
        }
        for pattern in &facts.patterns {
            let bindings: Vec<_> = pattern.subs.iter().map(|sub| text(sub.unwrap())).collect();
            events.push(format!(
                "pattern:{}:{:?}:{bindings:?}",
                pattern.variant, pattern.fields
            ));
        }
        for call in &facts.discarded {
            events.push(format!(
                "discard:{}:{}:{}:{}",
                text(call.node),
                call.selected.is_some() && call.prelude_debug,
                call.standard_debug,
                call.standard_dbg
            ));
        }
        Ok(())
    }

    fn fetched_debug(&self, _: &str, _: Span, _: Src<'_>, _: &mut DiagBuf) -> Result<(), String> {
        unreachable!("ruled out: the recorder requests checked facts only");
    }
}

#[test]
fn fetched_debug_event_reuses_dependency_check_entries_without_body_rechecks() {
    let mut root = MemorySources::default();
    root.insert(
        "src/main.hd",
        include_str!("programs/analysis/dependency_user.hd"),
    );
    // A named set keeps a last-run record, so the lint runs take the
    // dependency's `dbg` references from its row.
    let mut money = MemorySources::named("/w/money");
    money.insert(
        "src/lib.hd",
        include_str!("programs/analysis/dependency_money.hd"),
    );
    let store = MemoryStore::default();
    let host = hd_testkit::serial_host(&root, &store);
    let packages = Packages {
        requires: vec![("money".to_owned(), 1)],
        deps: vec![Dependency {
            name: "money".to_owned(),
            identity: "/w/money".to_owned(),
            sources: &money,
            requires: Vec::new(),
            fetched: true,
        }],
        ..Packages::default()
    };
    let goal = Goal::Analyze;

    let checked = build_packages(&host, "app", &packages, &goal);
    assert!(checked.diags.is_empty(), "{}", checked.render());
    assert!(!checked.counters.modules_checked.is_empty());

    for _ in 0..2 {
        let sink = Recorder::new(Requests::FETCHED_DEBUG);
        let lint = build_packages_with_analysis(&host, "app", &packages, &goal, Some(&sink));
        assert!(lint.diags.is_empty(), "{}", lint.render());
        let events = sink.take();
        assert_eq!(events.len(), 1);
        assert!(events[0].starts_with("fetched-debug:money:dbg("));
        assert_eq!(lint.analysis_diags.code, [Code::DbgInDependency]);
        assert!(lint.counters.modules_checked.is_empty());
    }
}

#[test]
fn check_and_lint_leave_the_references_index_cold() {
    let store = MemoryStore::default();
    let mut sources = MemorySources::default();
    sources.insert(
        "src/api.hd",
        include_str!("programs/analysis/marked_api.hd"),
    );
    sources.insert(
        "src/lib.hd",
        include_str!("programs/analysis/marked_calls.hd"),
    );
    let host = hd_testkit::serial_host(&sources, &store);
    let sink = TypedRecorder::default();
    for consumer in [None, Some(&sink as &dyn AnalysisSink)] {
        let out = build_packages_with_analysis(
            &host,
            "app",
            &Packages::default(),
            &Goal::Analyze,
            consumer,
        );
        assert!(!out.diags.has_errors(), "{}", out.render());
        assert_eq!(out.counters.hit("uses") + out.counters.miss("uses"), 0);
        assert!(
            store
                .drain_new()
                .iter()
                .all(|(kind, _)| *kind != EntryKind::Uses)
        );
    }
    let uses: Vec<_> = sink
        .take()
        .into_iter()
        .filter(|s| s.starts_with("use:"))
        .collect();
    // Resolution and call emission can both report the same token.
    assert!(!uses.is_empty());
    assert!(uses.iter().all(|event| event == "use:old"), "{uses:?}");
}

#[test]
fn checked_views_expose_completed_types_bindings_flow_patterns_and_callees() {
    let source = include_str!("programs/analysis/checked_views.hd");
    let store = MemoryStore::default();
    let checked = run(&store, source, None);
    assert!(!checked.diags.has_errors(), "{}", checked.render());
    assert_eq!(checked.counters.modules_checked, ["app.main"]);

    let sink = TypedRecorder::default();
    let out = run(&store, source, Some(&sink));
    assert!(!out.diags.has_errors(), "{}", out.render());
    assert_eq!(out.counters.miss("lint"), 1);
    assert_eq!(out.counters.modules_checked, ["app.main"]);
    let events = sink.take();
    assert!(
        events
            .iter()
            .any(|event| event == "comparison:remaining < 0:Some(Usize):Some(Usize)"),
        "{events:#?}"
    );
    assert!(
        events
            .iter()
            .any(|event| event == "binding:mut count:true:true"),
        "{events:#?}"
    );
    assert!(
        events
            .iter()
            .any(|event| { event == "pattern:Values:[\"left\", \"right\"]:[\"right\", \"left\"]" }),
        "{events:#?}"
    );
    assert!(
        events
            .iter()
            .any(|event| event == "discard:debug(+1):true:true:true"),
        "{events:#?}"
    );
    assert!(
        events.iter().any(|event| event == "unreachable:+2"),
        "{events:#?}"
    );

    let warm = TypedRecorder::default();
    let out = run(&store, source, Some(&warm));
    assert!(!out.diags.has_errors(), "{}", out.render());
    assert!(warm.take().is_empty());
    assert_eq!(out.counters.hit("lint"), 1);
    assert!(out.counters.modules_checked.is_empty());
}

#[test]
fn verified_modules_reach_the_hook_then_load_the_lint_cache() {
    let source = include_str!("programs/analysis/verified_modules.hd");
    let store = MemoryStore::default();
    let expected = ["module:app.main"];
    let cold_sink = Recorder::new(Requests::MODULE);
    let cold = run(&store, source, Some(&cold_sink));
    assert!(!cold.diags.has_errors(), "{}", cold.render());
    assert_eq!(cold_sink.take(), expected);
    assert_eq!(cold.analysis_diags.code, [Code::MixedScriptIdentifier]);
    assert_eq!(cold.counters.miss("lint"), 1);

    let warm_sink = Recorder::new(Requests::MODULE);
    let warm = run(&store, source, Some(&warm_sink));
    assert!(!warm.diags.has_errors(), "{}", warm.render());
    assert!(warm_sink.take().is_empty());
    assert!(warm.counters.modules_checked.is_empty());
    assert_eq!(warm.counters.hit("lint"), 1);
    assert_eq!(warm.analysis_diags.code, cold.analysis_diags.code);
    assert_eq!(warm.analysis_diags.primary, cold.analysis_diags.primary);
    assert_eq!(warm.analysis_diags.edits, cold.analysis_diags.edits);
    assert_eq!(warm.analysis_diags.text, cold.analysis_diags.text);
}

/// The findings of another consumer, such as another build of the linter,
/// are not this one's.
#[test]
fn findings_are_kept_under_the_consumers_identity() {
    let source = include_str!("programs/analysis/main_pass.hd");
    let store = MemoryStore::default();
    for (identity, runs) in [(1, 1), (2, 1), (1, 0), (2, 0)] {
        let sink = Recorder {
            identity: Hash128(identity),
            ..Recorder::new(Requests::MODULE)
        };
        let out = run(&store, source, Some(&sink));
        assert!(!out.diags.has_errors(), "{}", out.render());
        assert_eq!(sink.take().len(), runs, "{identity}");
        assert_eq!(out.analysis_diags.len(), 1);
    }
}

/// A consumer that fails is an internal error of the run, and the module
/// is not kept as one without findings.
#[test]
fn a_consumer_that_fails_is_an_error_and_keeps_no_findings() {
    let source = include_str!("programs/analysis/main_pass.hd");
    let store = MemoryStore::default();
    for _ in 0..2 {
        let sink = Recorder {
            fails: Some("the consumer ended"),
            ..Recorder::new(Requests::MODULE)
        };
        let out = run(&store, source, Some(&sink));
        assert_eq!(sink.take(), ["module:app.main"]);
        assert!(
            out.render().contains("the consumer ended"),
            "{}",
            out.render()
        );
        assert!(out.diags.has_errors() && out.analysis_diags.is_empty());
    }
    let sink = Recorder::new(Requests::MODULE);
    let out = run(&store, source, Some(&sink));
    assert_eq!(sink.take(), ["module:app.main"]);
    assert_eq!(out.analysis_diags.len(), 1);
}

/// Counts the bindings that own a disposable value no `using` registers.
#[derive(Default)]
struct Unbound(Mutex<usize>);

impl AnalysisSink for Unbound {
    fn requests(&self) -> Requests {
        Requests::CHECKED
    }

    fn identity(&self) -> Hash128 {
        Hash128(0)
    }

    fn diagnostic_code(&self, _: &str) -> Option<Code> {
        None
    }

    fn module(&self, module: &Module<'_>, _: &mut DiagBuf) -> Result<(), String> {
        let facts = module.facts.expect("the sink requests checked facts");
        let unbound = facts.bindings.iter().filter(|b| b.unbound_disposable);
        *self.0.lock().unwrap() += unbound.count();
        Ok(())
    }

    fn fetched_debug(&self, _: &str, _: Span, _: Src<'_>, _: &mut DiagBuf) -> Result<(), String> {
        Ok(())
    }
}

/// A body of `n` aliases of a registered binding and `n - 1` fresh ones:
/// the provenance visits each value and edge a bounded number of times,
/// so ten times the bindings is ten times the work.
#[test]
fn cleanup_provenance_is_linear_in_the_body() {
    let chain = include_str!("programs/analysis/disposable_chain.hd");
    let (head, rest) = chain.split_once("    # link\n").unwrap();
    let (link, tail) = rest.split_once("    # end\n").unwrap();
    let program = |n: usize| {
        let mut s = head.to_owned();
        for i in 1..n {
            let at = link.replace("alias_0", &format!("alias_{}", i - 1));
            s.push_str(&at.replace("_next", &format!("_{i}")));
        }
        s + &tail.replace("_next", &format!("_{}", n - 1))
    };
    let measure = |n: usize| {
        let (source, sink) = (program(n), Unbound::default());
        let (out, work) = hd_check::work::count_cleanup_provenance(|| {
            run(&MemoryStore::default(), &source, Some(&sink))
        });
        assert!(!out.diags.has_errors(), "{}", out.render());
        assert_eq!(*sink.0.lock().unwrap(), n - 1);
        work
    };
    let (small, large) = (measure(20), measure(200));
    assert!(small > 0);
    assert!(
        large <= small * 11,
        "work {small} at 20 bindings, {large} at 200"
    );
}

#[test]
fn cached_finding_spans_follow_comment_only_line_shifts() {
    let store = MemoryStore::default();
    let source = include_str!("programs/analysis/main_pass.hd");
    let cold_sink = Recorder::new(Requests::MODULE);
    let cold = run(&store, source, Some(&cold_sink));
    assert!(!cold.diags.has_errors(), "{}", cold.render());
    assert_eq!(cold.analysis_diags.len(), 1);

    let prefix = "# inserted comment\n\n";
    let shifted = format!("{prefix}{source}");
    let warm_sink = Recorder::new(Requests::MODULE);
    let warm = run(&store, &shifted, Some(&warm_sink));
    assert!(!warm.diags.has_errors(), "{}", warm.render());
    assert!(warm_sink.take().is_empty());
    assert!(warm.counters.modules_checked.is_empty());
    assert_eq!(warm.counters.hit("lint"), 1);
    let delta = u32::try_from(prefix.len()).unwrap();
    assert_eq!(
        warm.analysis_diags.primary[0].lo,
        cold.analysis_diags.primary[0].lo + delta
    );
    assert_eq!(
        warm.analysis_diags.primary[0].hi,
        cold.analysis_diags.primary[0].hi + delta
    );
    assert_eq!(
        warm.analysis_diags.edits[0].span.lo,
        cold.analysis_diags.edits[0].span.lo + delta
    );
    let span = warm.analysis_diags.primary[0];
    assert_eq!(
        &warm.texts[span.file.idx()][span.lo as usize..span.hi as usize],
        "main"
    );
}

#[test]
fn lint_entries_from_another_toolchain_are_cache_misses() {
    let source = include_str!("programs/analysis/main_pass.hd");
    let store = MemoryStore::default();
    let cold_sink = Recorder::new(Requests::MODULE);
    let cold = run(&store, source, Some(&cold_sink));
    assert!(!cold.diags.has_errors(), "{}", cold.render());
    let written = store.drain_new();
    let entry = written.iter().find(|(kind, _)| *kind == EntryKind::Lint);
    let key = entry.expect("a findings entry").1;
    let foreign = encode_entry(
        EntryKind::Lint,
        LAYOUT_VERSION,
        key,
        Hash128(1),
        0,
        &[(0, 0, &[])],
    );
    store.put(EntryKind::Lint, &key, &foreign);

    let sink = Recorder::new(Requests::MODULE);
    let out = run(&store, source, Some(&sink));
    assert!(!out.diags.has_errors(), "{}", out.render());
    assert!(!sink.take().is_empty());
    assert_eq!(out.counters.miss("lint"), 1);
    assert_eq!(out.counters.modules_checked, ["app.main"]);
}

#[test]
fn changing_one_module_misses_only_its_lint_entry() {
    fn build(store: &MemoryStore, b_body: &str, sink: &Recorder) -> hd_driver::Output {
        let mut sources = MemorySources::default();
        sources.insert("a.hd", include_str!("programs/analysis/a_pass.hd"));
        sources.insert("b.hd", &format!("pub fn b() -> void:\n{b_body}\n"));
        let host = hd_testkit::serial_host(&sources, store);
        build_packages_with_analysis(
            &host,
            "app",
            &Packages::default(),
            &Goal::Analyze,
            Some(sink),
        )
    }

    let store = MemoryStore::default();
    let cold_sink = Recorder::new(Requests::MODULE);
    let cold = build(&store, "    pass", &cold_sink);
    assert!(!cold.diags.has_errors(), "{}", cold.render());
    assert_eq!(cold.analysis_diags.len(), 2);

    let warm_sink = Recorder::new(Requests::MODULE);
    let warm = build(&store, "    pass", &warm_sink);
    assert!(!warm.diags.has_errors(), "{}", warm.render());
    assert!(warm_sink.take().is_empty());
    assert_eq!(warm.counters.hit("lint"), 2);

    let changed_sink = Recorder::new(Requests::MODULE);
    let changed = build(&store, "    _ := +1", &changed_sink);
    assert!(!changed.diags.has_errors(), "{}", changed.render());
    assert_eq!(changed_sink.take(), ["module:app.b"]);
    assert_eq!(changed.counters.hit("lint"), 1);
    assert_eq!(changed.counters.miss("lint"), 1);
    assert_eq!(changed.counters.modules_checked, ["app.b"]);
}

#[test]
fn errors_discard_findings() {
    let store = MemoryStore::default();
    let sink = Recorder::new(Requests::MODULE);
    let out = run(
        &store,
        include_str!("programs/analysis/main_pass.hd"),
        Some(&sink),
    );
    assert!(!out.diags.has_errors(), "{}", out.render());
    assert_eq!(sink.take(), ["module:app.main"]);
    assert_eq!(out.analysis_diags.len(), 1);

    let failed = Recorder::new(Requests::MODULE);
    let out = run(
        &MemoryStore::default(),
        include_str!("programs/analysis/main_missing_name.hd"),
        Some(&failed),
    );
    assert!(out.diags.has_errors());
    assert!(failed.take().is_empty());
    assert!(out.analysis_diags.is_empty());
}

#[test]
fn ordinary_builds_do_not_run_analysis() {
    let mut sources = MemorySources::default();
    sources.insert("main.hd", include_str!("programs/analysis/main_pass.hd"));
    let store = MemoryStore::default();
    let host = hd_testkit::serial_host(&sources, &store);
    let out = build_packages(&host, "app", &Packages::default(), &Goal::Analyze);
    assert!(!out.diags.has_errors(), "{}", out.render());
    assert!(out.analysis_diags.is_empty());
    assert_eq!(out.counters.hit("lint") + out.counters.miss("lint"), 0);
}

#[test]
fn no_requests_keep_warm_checks_warm() {
    let source = include_str!("programs/analysis/value_fn.hd");
    let store = MemoryStore::default();
    let cold = run(&store, source, None);
    assert!(!cold.diags.has_errors(), "{}", cold.render());
    assert!(!cold.counters.modules_checked.is_empty());

    let sink = Recorder::new(Requests::NONE);
    let warm = run(&store, source, Some(&sink));
    assert!(!warm.diags.has_errors(), "{}", warm.render());
    assert!(sink.take().is_empty());
    assert!(warm.counters.modules_checked.is_empty());
    assert!(warm.counters.hit("check") > 0);
    assert_eq!(warm.counters.hit("lint") + warm.counters.miss("lint"), 0);
}

#[test]
fn module_findings_are_merged_in_source_table_order() {
    fn build(executor: Executor) -> Vec<u32> {
        let mut sources = MemorySources::default();
        sources.insert("b.hd", include_str!("programs/analysis/b_pass.hd"));
        sources.insert("a.hd", include_str!("programs/analysis/a_pass.hd"));
        let store = MemoryStore::default();
        let host = Host {
            executor,
            ..hd_testkit::serial_host(&sources, &store)
        };
        let sink = Recorder::new(Requests::MODULE);
        let out = build_packages_with_analysis(
            &host,
            "app",
            &Packages::default(),
            &Goal::Analyze,
            Some(&sink),
        );
        assert!(!out.diags.has_errors(), "{}", out.render());
        out.analysis_diags
            .primary
            .iter()
            .map(|span| span.file.raw())
            .collect()
    }

    let serial = build(Executor::Serial(SerialOrder::Priority));
    let pool = build(Executor::Pool(4));
    assert_eq!(serial, pool);
    assert_eq!(serial.len(), 2);
    assert!(serial.is_sorted());
}
