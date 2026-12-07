//! Checked count audit, one run per named program (no timings or full suite).
//! ```sh
//! HD_CACHE=target/count-audit cargo run -p hd_driver --features checked-report \
//! --example count_audit -- bench/programs/closures/main.hd
//! ```
#[cfg(feature = "checked-report")]
fn main() {
    use hd_base::SliceSort as _;
    use std::io::Write as _;
    let mut programs: Vec<_> = std::env::args().skip(1).collect();
    if programs.is_empty() {
        programs.extend(
            hd_testkit::benchmark_paths(std::path::Path::new("."))
                .unwrap_or_else(|error| {
                    eprintln!("benchmarks: {error}");
                    std::process::exit(1)
                })
                .into_iter()
                .map(|p| p.to_string_lossy().into_owned()),
        );
        programs.sort_stable();
    }
    let store = hd_cache::MemoryStore::default();
    let mut stdout = std::io::stdout().lock();
    for program in programs {
        let source = std::fs::read_to_string(&program).expect("program source");
        stdout
            .write_all(audit(&program, &source, &store).as_bytes())
            .unwrap();
    }
}

/// Builds `source` as a checked program that asks for the count report
/// (`Packages::report`; `checked` alone links no report hooks), runs it on
/// Node, and returns its JSONL: one `{program, sites}` record per report.
#[cfg(feature = "checked-report")]
fn audit(program: &str, source: &str, store: &hd_cache::MemoryStore) -> String {
    use hd_driver::{Goal, Packages};
    use hd_project::MemorySources;
    use std::{io::Write as _, process::Stdio};
    hd_driver::copy_report_label(program);
    let mut sources = MemorySources::default();
    sources.insert("main.hd", source);
    if std::path::Path::new(program).is_file() {
        sources =
            hd_testkit::benchmark_sources(std::path::Path::new(program)).unwrap_or_else(|error| {
                eprintln!("{program}: {error}");
                std::process::exit(1)
            });
    }
    let host = hd_testkit::serial_host(&sources, store);
    let out = hd_driver::build_packages(
        &host,
        "audit",
        &Packages {
            checked: true,
            report: true,
            ..Packages::default()
        },
        &Goal::Program {
            entry: "main".into(),
        },
    );
    assert!(!out.diags.has_errors(), "{program}: {}", out.render());
    let wasm = out.wasm.expect("checked program");
    let node = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../host/node.ts");
    let script = format!(
        r"
        import {{pathToFileURL}} from 'node:url';
        const {{createHost}}=await import(pathToFileURL({:?}));
        const module=await WebAssembly.compile(new Uint8Array({wasm:?}));
        const errors=[];
        const host=createHost({{out(){{}},err(x){{errors.push(x)}}}},{{module,program:{program:?}, countAudit(sites){{console.log(JSON.stringify({{program:{program:?},sites}}));}} }});
        try {{ const instance=await WebAssembly.instantiate(module,host.imports);
            const result=await host.run(instance,'hd.init','hd.poll');
            if(result.status!==0)throw new Error(errors.join(''));
        }} finally {{ host.close(); }}
    ",
        node.to_str().unwrap()
    );
    let mut child = hd_testkit::node::command()
        .arg("--input-type=module")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("Node runtime");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(script.as_bytes())
        .unwrap();
    let output = child.wait_with_output().expect("count audit");
    assert!(output.status.success(), "audit failed: {program}");
    String::from_utf8(output.stdout).expect("UTF-8 report")
}

/// #2765: the example printed nothing, because it built without
/// `Packages::report`. The probe's list goes through `map` twice, so its
/// record must name the program and `List.map`'s site counted twice.
#[cfg(all(test, feature = "checked-report"))]
#[test]
fn a_named_program_reports_its_count_sites() {
    let source = include_str!("../tests/std_rt/count_audit_probe.hd");
    let report = audit("probe.hd", source, &hd_cache::MemoryStore::default());
    let records: Vec<&str> = report.lines().collect();
    assert!(!records.is_empty(), "no count report: {report:?}");
    for record in &records {
        assert!(
            record.starts_with(r#"{"program":"probe.hd","sites":["#),
            "{record}"
        );
    }
    assert!(
        report.contains(r#""function":"std/collections.list/impl[T] List[T].map""#)
            && report.contains(r#""reason":"second owner","count":"2""#),
        "no List.map site counted twice: {report}"
    );
}

#[cfg(not(feature = "checked-report"))]
fn main() {
    panic!("count_audit requires --features checked-report");
}
