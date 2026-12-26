//! What a request of the language server costs the front stage, which the
//! server's own tests (`tests/command/tests/lsp.hd`) cannot see: how much each run checks
//! again.

use std::fmt::Write as _;

use hd_cache::{CacheStore, EntryKind, MemoryStore};
use hd_driver::ide::{Answered, Ask, Query, analyze};
use hd_driver::{Host, Packages, Reuse};
use hd_project::MemorySources;

/// One package, `app`, with what its runs decoded.
struct App {
    sources: MemorySources,
    store: MemoryStore,
    reuse: Reuse,
}

impl App {
    fn new(files: &[(&str, &str)]) -> Self {
        let mut sources = MemorySources::named("lsp-test");
        for (path, text) in files {
            sources.insert(path, text);
        }
        App {
            sources,
            store: MemoryStore::default(),
            reuse: Reuse::default(),
        }
    }

    /// The run that `ask` about the first `at` of `file` makes, where `open`
    /// says what the editor has of two files.
    fn run(&self, ask: Ask, file: &str, at: &str, open: &[(&str, &str)]) -> Answered {
        let text = open.iter().find(|(f, _)| *f == file).expect("open").1;
        let query = Query {
            file: file.to_owned(),
            offset: u32::try_from(text.find(at).expect("the name")).expect("a byte"),
            ask,
        };
        let packages = Packages {
            reuse: Some(&self.reuse),
            ..Packages::default()
        };
        let host = Host::serial(hd_testkit::std_library(), &self.sources, &self.store);
        analyze(&host, "app", packages, open, query)
    }
}

/// Module `n` of a numbered package: `pub fn fN() -> i64` returning `N`,
/// with `tail` after it.
fn numbered(n: &str, tail: &str) -> String {
    include_str!("../tests/command/programs/lsp/numbered.hd")
        .replace('N', n)
        .replacen(&format!("    {n}\n"), &format!("    {n}{tail}\n"), 1)
}

#[test]
fn a_request_after_an_edit_rechecks_only_the_edited_module() {
    let mut files = vec![("src/lib.hd".to_owned(), String::new())];
    let mut lib = String::new();
    for i in 0..20 {
        let _ = writeln!(lib, "use pkg.m{i}");
        files.push((format!("src/m{i}.hd"), numbered(&i.to_string(), "")));
    }
    files[0].1.clone_from(&lib);
    let refs: Vec<_> = files.iter().map(|(p, t)| (&**p, &**t)).collect();
    let app = App::new(&refs);
    let run = |text: &str| {
        let open = [("src/lib.hd", &*lib), ("src/m3.hd", text)];
        app.run(Ask::Refers, "src/m3.hd", "f3", &open).counters
    };
    let cold = run(&numbered("3", ""));
    let checked = &cold.modules_checked;
    assert!(checked.len() >= 21, "{checked:?}");
    // Unchanged: nothing is checked again.
    let same = run(&numbered("3", "")).modules_checked;
    assert!(same.is_empty(), "{same:?}");
    // A body edit checks its module alone and builds no interface.
    let warm = run(&numbered("3", " + 0"));
    assert_eq!(warm.modules_checked, ["app.m3"]);
    assert!(warm.ifaces_built.is_empty(), "{:?}", warm.ifaces_built);
}

#[test]
fn a_completion_checks_the_queried_module_again_and_reads_the_rest() {
    let text = include_str!("../tests/command/programs/lsp/lib.hd");
    let shapes = include_str!("../tests/command/programs/lsp/shapes.hd");
    let app = App::new(&[("src/lib.hd", text), ("src/shapes.hd", shapes)]);
    let run = || {
        app.run(
            Ask::Complete,
            "src/lib.hd",
            "area(",
            &[("src/lib.hd", text)],
        )
    };
    let cold = run();
    // Warm: only the queried module is checked, its facts kept.
    let warm = run();
    assert_eq!(warm.counters.modules_checked, ["app"]);
    let built = &warm.counters.ifaces_built;
    assert!(built.is_empty(), "{built:?}");
    assert_eq!(warm.answer, cold.answer);
}

#[test]
fn references_reuse_other_names_and_only_reindex_an_edited_module() {
    let lib = include_str!("../tests/command/programs/lsp/lib.hd");
    let shapes = include_str!("../tests/command/programs/lsp/shapes.hd");
    let user = include_str!("../tests/command/programs/lsp/area_user.hd");
    for width in [2, 20] {
        let names: Vec<_> = (0..width).map(|i| format!("src/user{i}.hd")).collect();
        let mut files = vec![("src/lib.hd", lib), ("src/shapes.hd", shapes)];
        files.extend(names.iter().map(|name| (name.as_str(), user)));
        let app = App::new(&files);
        let run = |name: &str, text: &str| {
            let open = [("src/lib.hd", lib), ("src/user0.hd", text)];
            app.run(Ask::Uses, "src/lib.hd", name, &open).counters
        };
        assert_eq!(run("area(", user).miss("uses"), width + 2);
        let sizes: Vec<_> = app
            .store
            .drain_new()
            .into_iter()
            .filter(|(k, _)| *k == EntryKind::Uses)
            .map(|(k, key)| app.store.get(k, &key).expect("index").len())
            .collect();
        assert_eq!(sizes.len(), width + 2);
        assert!(sizes.iter().all(|&size| size < 512), "{sizes:?}");
        let other = run("total", user);
        assert_eq!(other.hit("uses"), width + 2);
        assert!(other.modules_checked.is_empty());
        // Same check key, new offsets.
        assert_eq!(run("area(", &format!("\n{user}")).miss("uses"), 0);
        let changed = run("area(", &user.replace(" * area(3)", ""));
        assert_eq!(changed.modules_checked, ["app.user0"]);
        assert_eq!(changed.miss("uses"), 1);
        assert_eq!(changed.hit("uses"), width + 1);
    }
}
