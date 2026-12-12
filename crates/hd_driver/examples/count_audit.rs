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
    let root = std::env::current_dir().unwrap_or_else(|error| failed(&error));
    let cases = match hd_testkit::benchmark_cases(&root) {
        Ok(cases) => cases,
        Err(error) if !programs.is_empty() && error.kind() == std::io::ErrorKind::NotFound => {
            Vec::new()
        }
        Err(error) => failed(&error),
    };
    if programs.is_empty() {
        programs.extend(cases.iter().filter(|case| case.audit).map(|case| {
            std::path::Path::new(".")
                .join(&case.hd)
                .to_string_lossy()
                .into_owned()
        }));
        programs.sort_stable();
    }
    let inputs = catalogue_inputs(&root, cases).unwrap_or_else(|error| failed(&error));
    let store = hd_cache::MemoryStore::default();
    let mut stdout = std::io::stdout().lock();
    for program in programs {
        let source = std::fs::read_to_string(&program).expect("program source");
        let input = std::path::Path::new(&program)
            .canonicalize()
            .ok()
            .and_then(|path| inputs.get(&path));
        stdout
            .write_all(audit(&program, &source, &store, input).as_bytes())
            .unwrap();
    }
}

#[cfg(feature = "checked-report")]
fn failed<T>(error: &std::io::Error) -> T {
    eprintln!("benchmarks: {error}");
    std::process::exit(1)
}

#[cfg(feature = "checked-report")]
struct RunInput {
    args: Vec<String>,
    read: Vec<String>,
    cwd: std::path::PathBuf,
}

#[cfg(feature = "checked-report")]
fn catalogue_inputs(
    root: &std::path::Path,
    cases: Vec<hd_testkit::BenchmarkCase>,
) -> std::io::Result<hd_base::HashMap<std::path::PathBuf, RunInput>> {
    let mut inputs = hd_base::HashMap::default();
    // cost: O(cases + input bytes), one canonical-source index built once;
    // each executed program then uses one path probe and one hash lookup.
    for case in cases {
        let path = root.join(case.hd).canonicalize()?;
        let read = case
            .read_files
            .into_iter()
            .map(|file| {
                let path = root.join(file);
                path.to_str().map(str::to_owned).ok_or_else(|| {
                    std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "benchmark file path is not UTF-8",
                    )
                })
            })
            .collect::<std::io::Result<Vec<_>>>()?;
        inputs.entry(path).or_insert(RunInput {
            args: case.full,
            read,
            cwd: root.to_owned(),
        });
    }
    Ok(inputs)
}

#[cfg(feature = "checked-report")]
fn input_options(input: Option<&RunInput>) -> String {
    let Some(input) = input else {
        return String::new();
    };
    let array = |items: &[String]| {
        format!(
            "[{}]",
            items
                .iter()
                .map(|s| hd_base::json::quote(s))
                .collect::<Vec<_>>()
                .join(",")
        )
    };
    format!(
        "args:{},grants:{{FsRead:{}}},",
        array(&input.args),
        array(&input.read)
    )
}

/// Builds `source` as a checked program that asks for the count report
/// (`Packages::report`; `checked` alone links no report hooks), runs it on
/// Node, and returns its JSONL: one `{program, sites}` record per report.
#[cfg(feature = "checked-report")]
fn audit(
    program: &str,
    source: &str,
    store: &hd_cache::MemoryStore,
    input: Option<&RunInput>,
) -> String {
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
    let options = input_options(input);
    let script = format!(
        r"
        import {{pathToFileURL}} from 'node:url';
        const {{createHost}}=await import(pathToFileURL({:?}));
        const module=await WebAssembly.compile(new Uint8Array({wasm:?}));
        const errors=[];
        const host=createHost({{out(){{}},err(x){{errors.push(x)}}}},{{module,program:{program:?},{options} countAudit(sites){{console.log(JSON.stringify({{program:{program:?},sites}}));}} }});
        try {{ const instance=await WebAssembly.instantiate(module,host.imports);
            const result=await host.run(instance,'hd.init','hd.poll');
            if(result.status!==0)throw new Error(errors.join(''));
        }} finally {{ host.close(); }}
    ",
        node.to_str().unwrap()
    );
    let mut command = hd_testkit::node::command();
    if let Some(input) = input {
        command.current_dir(&input.cwd);
    }
    let mut child = command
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
/// `Packages::report`. The probe's `grow` runs twice and keeps a second
/// owner of a list it reads before a push, so its record must name the
/// program and `grow`'s site counted twice.
#[cfg(all(test, feature = "checked-report"))]
#[test]
#[ignore = "#3099: fails after the #3059 switch"]
fn a_named_program_reports_its_count_sites() {
    let source = include_str!("../tests/std_rt/count_audit_probe.hd");
    let report = audit("probe.hd", source, &hd_cache::MemoryStore::default(), None);
    let records: Vec<&str> = report.lines().collect();
    assert!(!records.is_empty(), "no count report: {report:?}");
    for record in &records {
        assert!(
            record.starts_with(r#"{"program":"probe.hd","sites":["#),
            "{record}"
        );
    }
    assert!(
        report.contains(
            r#"{"function":"audit/main/grow","file":"probe.hd","line":5,"reason":"second owner","count":"2"}"#
        ),
        "no `grow` site counted twice: {report}"
    );
}

#[cfg(all(test, feature = "checked-report"))]
#[test]
fn catalogue_inputs_round_trip_in_javascript_and_unknown_grants_stay_default() -> std::io::Result<()>
{
    let known = RunInput {
        args: vec!["12".into(), "quote\"".into(), "line\n\0x".into()],
        read: vec!["/repo/input file.b".into()],
        cwd: std::path::PathBuf::from("."),
    };
    let empty = RunInput {
        args: Vec::new(),
        read: Vec::new(),
        cwd: std::path::PathBuf::from("."),
    };
    for (input, expected) in [
        (
            Some(&known),
            r#"{"args":["12","quote\"","line\n\u0000x"],"grants":{"FsRead":["/repo/input file.b"]}}"#,
        ),
        (Some(&empty), r#"{"args":[],"grants":{"FsRead":[]}}"#),
        (None, "{}"),
    ] {
        let script = format!(
            "const options={{{}}};process.stdout.write(JSON.stringify(options));",
            input_options(input),
        );
        let mut command = hd_testkit::node::command();
        command.args(["--input-type=module", "-e", &script]);
        let output = hd_testkit::cdylib::output_within(command, std::time::Duration::from_secs(10))
            .map_err(std::io::Error::other)?;
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
    }
    Ok(())
}

#[cfg(not(feature = "checked-report"))]
fn main() {
    panic!("count_audit requires --features checked-report");
}
