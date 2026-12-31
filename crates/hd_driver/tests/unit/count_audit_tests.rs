//! A focused runtime test, independent of the aggregate std runner.
use hd_driver::*;
use std::io::Write as _;
use std::process::Stdio;

/// Both targets: a counter's place crosses to the host as an address.
const TARGETS: [WasmTarget; 2] = [WasmTarget::Wasm32, WasmTarget::Wasm64];

#[test]
fn pending_counts_stop_at_observation_boundaries() {
    for target in TARGETS {
        pending_counts_on(target);
    }
}

fn pending_counts_on(wasm_target: WasmTarget) {
    let mut sources = hd_testkit::std_sources();
    sources.insert(
        "rt_count_pair_tests/mod.hd",
        include_str!("../std_rt/count_pair_detector.hd"),
    );
    let store = hd_cache::MemoryStore::default();
    let host = hd_testkit::serial_host(&sources, &store);
    let out = build_packages(
        &host,
        "std",
        &Packages {
            wasm_target,
            ..Packages::default()
        },
        &Goal::Program {
            entry: "rt_count_pair_tests".into(),
        },
    );
    assert!(!out.diags.has_errors(), "{}", out.render());
    let wasm = out.wasm.expect("detector program builds");
    run_detector(&wasm, "");
}

#[cfg(feature = "checked-report")]
#[test]
fn emitted_pairs_have_source_lines_and_observation_barriers() {
    for target in TARGETS {
        emitted_pairs_on(target);
    }
}

#[cfg(feature = "checked-report")]
fn emitted_pairs_on(wasm_target: WasmTarget) {
    let mut sources = hd_testkit::std_sources();
    sources.insert(
        "rt_count_pair_tests/mod.hd",
        include_str!("../std_rt/count_pair_emission.hd"),
    );
    let store = hd_cache::MemoryStore::default();
    let host = hd_testkit::serial_host(&sources, &store);
    let build = |target| {
        let out = build_packages(
            &host,
            "std",
            &Packages {
                wasm_target,
                target,
                checked: true,
                report: true,
                ..Packages::default()
            },
            &Goal::Program {
                entry: "rt_count_pair_tests".into(),
            },
        );
        assert!(!out.diags.has_errors(), "{}", out.render());
        out.wasm.expect("checked program builds")
    };
    let wasm = build(EngineTarget::V8);
    #[cfg(feature = "native")]
    for wasm in [&wasm, &build(EngineTarget::Native)] {
        reports_on_native(wasm_target, wasm);
    }
    run_detector(
        &wasm,
        r"
        const report=await import(new URL('./checked-report.ts',pathToFileURL(CORE)));
        const rows=report.countPairRows(module,instance);
        assert.ok(rows, 'metadata exists');
        assert.deepEqual(rows.filter(r=>r.function.includes('/redundant')), [{
          function:'std/rt_count_pair_tests/redundant', file:'rt_count_pair_tests/mod.hd', line:12, reason:'source call', count:'3'
        }]);
        assert.equal(rows.some(r=>r.function.includes('/needed_')),false,JSON.stringify(rows));
        assert.equal(snapshots[0].find(r=>r.function.endsWith('/redundant')).count,'3');
        // A second run on the instance initializes nothing again
        // (module.init.cycle.once), so the pair table keeps its counts and
        // the run's own `main` adds three more. The host reports each
        // snapshot's difference: those three, not the cumulative six.
        await host.run(instance,'hd.init','hd.poll');
        assert.deepEqual(snapshots.at(-1).filter(r=>r.function.includes('/redundant')), [{
          function:'std/rt_count_pair_tests/redundant', file:'rt_count_pair_tests/mod.hd', line:12, reason:'source call', count:'3'
        }], 'a repeated snapshot does not double count');
    ",
    );
}

/// The native host prints the checked report of `wasm` too.
#[cfg(all(feature = "checked-report", feature = "native"))]
fn reports_on_native(wasm_target: WasmTarget, wasm: &[u8]) {
    let config = hd_host::EngineConfig {
        linked: true,
        ..hd_host::EngineConfig::default()
    };
    let setup = hd_run::HostSetup {
        grants: hd_run::Grants::default(),
        limits: hd_run::Limits::default(),
        args: Vec::new(),
        program: String::new(),
    };
    let ran = hd_host::run_captured(config, wasm, &setup).unwrap_or_else(|error| panic!("{error}"));
    let report = String::from_utf8_lossy(&ran.stderr);
    assert!(
        ran.status == 0 && report.starts_with("cycles freed: "),
        "the native host on {wasm_target:?} reports what it freed: {report}"
    );
    let sites = sites(wasm);
    let pairs: Vec<_> = String::from_utf8_lossy(&ran.stdout)
        .lines()
        .map(|line| {
            let (site, count) = line.split_once(' ').expect("a site and its count");
            let (function, line, reason) = &sites[&site.parse().unwrap()];
            (function.clone(), *line, reason.clone(), count.to_owned())
        })
        .filter(|(function, ..)| function.contains("/redundant") || function.contains("/needed_"))
        .collect();
    let redundant = "std/rt_count_pair_tests/redundant".to_owned();
    assert_eq!(
        pairs,
        [(redundant, 12, "source call".to_owned(), "3".to_owned())],
        "the functions of the machine have the same pairs"
    );
}

/// The function, the line and the reason of each count site of `wasm`.
#[cfg(all(feature = "checked-report", feature = "native"))]
fn sites(wasm: &[u8]) -> std::collections::BTreeMap<u32, (String, u32, String)> {
    const NAME: &str = "hd.count.sites";
    let sections = hd_run::sections_of(wasm, &[], &[NAME]).expect("sections");
    let [(_, section)] = sections[..] else {
        panic!("one section of sites");
    };
    // Its name, after one byte that says how long it is, and a version.
    let mut left = hd_base::wire::Reader::new(&section[1 + NAME.len() + 1..]);
    let mut out = std::collections::BTreeMap::new();
    while !left.at_end() {
        let (id, function) = (left.u32(), left.str().to_owned());
        left.str();
        let line = left.u32();
        out.insert(id, (function, line, left.str().to_owned()));
    }
    out
}

fn run_detector(wasm: &[u8], check: &str) {
    let core = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../host/core.ts");
    let script = format!(
        "import assert from 'node:assert/strict';\n\
         import {{pathToFileURL}} from 'node:url';\n\
         const CORE={:?};\n\
         const {{createCoreHost}}=await import(pathToFileURL(CORE));\n\
         const module=await WebAssembly.compile(new Uint8Array({wasm:?}));\n\
         const errors=[]; const snapshots=[];\n\
         const host=createCoreHost({{out(){{}},err(x){{errors.push(x)}}}},{{module,countAudit(rows){{snapshots.push(rows)}}}});\n\
         try{{const instance=await WebAssembly.instantiate(module,host.imports);\n\
         const result=await host.run(instance,'hd.init','hd.poll');\n\
         assert.equal(result.status,0,errors.join(''));{check}}}finally{{host.close();}}\n",
        core.to_str().expect("core path"),
    );
    let mut child = hd_testkit::node::command()
        .args(["--input-type=module"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("Node runtime");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(script.as_bytes())
        .unwrap();
    let result = child.wait_with_output().expect("run detector");
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}
