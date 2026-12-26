//! What several test modules share: a one-file program build and the package
//! host's JavaScript runner.

use hd_cache::MemoryStore;
use hd_driver::{Goal, Output, Packages, build_packages};
use hd_project::MemorySources;

#[cfg(feature = "host-artifacts")]
pub fn run_package_host_javascript(out: &Output, body: &str) {
    use std::io::Write as _;
    use std::process::Stdio;
    let core = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../host/core.ts");
    let artifacts = out.host_artifacts.as_ref().unwrap();
    let tables = hd_host_abi::c::encode(&artifacts.c_tables);
    let glue = hd_stages::testing::host_abi()
        .javascript(&artifacts.contract.encode(), &tables)
        .unwrap();
    let script = format!(
        "\
import assert from 'node:assert/strict';
import {{ pathToFileURL }} from 'node:url';
const coreURL = pathToFileURL({:?});
const {{ createCoreHost: createBaseHost }} = await import(coreURL);
const {{ createPackageRuntime, readPackageContract }} = await import(new URL('package-providers.ts', coreURL));
const createCoreHost = (sink, env, layer) =>
  createBaseHost(sink, {{ ...env, createPackageRuntime, readPackageContract }}, layer);
const glue = await import('data:text/javascript,' + encodeURIComponent({glue:?}));
const module = await WebAssembly.compile(new Uint8Array({:?}));
const output = [], errors = [];
const sink = {{ out: text => output.push(text), err: text => errors.push(text) }};
{body}
",
        core.to_str().unwrap(),
        out.wasm.as_ref().unwrap(),
    );
    let mut child = hd_testkit::node::command()
        .args(["--input-type=module"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("Node for package host integration");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(script.as_bytes())
        .unwrap();
    let result = child.wait_with_output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

/// Builds the program `text` as `app` into `store` with `packages`, on a
/// pool of `jobs` threads, or serially for `None`.
pub fn build_on(
    store: &MemoryStore,
    text: &str,
    packages: &Packages<'_>,
    jobs: Option<usize>,
) -> hd_driver::Output {
    let mut sources = MemorySources::default();
    sources.insert("main.hd", text);
    let mut host = hd_testkit::serial_host(&sources, store);
    if let Some(jobs) = jobs {
        host.executor = hd_driver::Executor::Pool(jobs);
    }
    let out = build_packages(
        &host,
        "app",
        packages,
        &Goal::Program {
            entry: "main".into(),
        },
    );
    assert!(!out.diags.has_errors(), "{}", out.render());
    out
}
