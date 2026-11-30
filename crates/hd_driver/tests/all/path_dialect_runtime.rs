//! Work-count oracle for the lazy immutable runtime path fact.
use hd_driver::{BuildProfile, Executor, Goal, Host, NoClock, OptLevel, Packages};
use hd_sched::SerialOrder;
use std::io::Write as _;
use std::process::Stdio;

// Add one export only: every original instruction, type and index is unchanged.
// Calls from JS cannot be folded out of the guest's loop by the hd optimizer.
fn expose_query(wasm: &[u8], index: u32) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut output = wasm[..8].to_vec();
    let mut found = false;
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        let payload = payload?;
        let Some((id, range)) = payload.as_section() else {
            continue;
        };
        let start = usize::try_from(range.start)?;
        let end = usize::try_from(range.end)?;
        let mut section = wasm[start..end].to_vec();
        if id == 7 {
            found = true;
            let mut reader = wasmparser::BinaryReader::new(&section, range.start);
            let count = reader
                .read_var_u32()?
                .checked_add(1)
                .ok_or("too many test exports")?;
            let after_count = usize::try_from(reader.original_position())?;
            section.clear();
            hd_base::leb::put(&mut section, u64::from(count));
            section.extend_from_slice(&wasm[after_count..end]);
            hd_base::leb::put(&mut section, 5);
            section.extend_from_slice(b"probe");
            section.push(0);
            hd_base::leb::put(&mut section, u64::from(index));
        }
        output.push(id);
        hd_base::leb::put(&mut output, u64::try_from(section.len())?);
        output.extend(section);
    }
    if !found {
        return Err("test program has no exports".into());
    }
    Ok(output)
}

#[test]
fn path_dialect_is_queried_once_and_unused_code_queries_nothing()
-> Result<(), Box<dyn std::error::Error>> {
    let used = include_str!("../cases/intrinsics/host-path-dialect-is-a-lazy-fact.hd");
    let unused = include_str!("../cases/intrinsics/unused-host-path-dialect-has-no-import.hd");
    let store = crate::warm_store();
    for target in [hd_base::EngineTarget::V8, hd_base::EngineTarget::Wasmtime] {
        for level in [OptLevel::Dev, OptLevel::Optimized] {
            for width in [0, 1000, 10000] {
                let source = if width == 0 {
                    unused.to_owned()
                } else {
                    used.replace("0..1000", &format!("0..{width}"))
                };
                let mut sources = hd_testkit::std_sources();
                sources.insert("rt_tests/stage_case.hd", &source);
                let host = Host {
                    std: hd_testkit::std_library(),
                    sources: &sources,
                    store: &store,
                    clock: &NoClock,
                    render_tir: &[],
                    executor: Executor::Serial(SerialOrder::Priority),
                };
                let out = hd_driver::build_packages(
                    &host,
                    "std",
                    &Packages {
                        target,
                        level,
                        std_leaf: Some("rt_tests/stage_case.hd"),
                        checked: true,
                        instruction_origins: true,
                        build_profile: if level == OptLevel::Optimized {
                            BuildProfile::Release
                        } else {
                            BuildProfile::Checked
                        },
                        ..Packages::default()
                    },
                    &Goal::Program {
                        entry: "rt_tests.stage_case".into(),
                    },
                );
                assert!(!out.diags.has_errors(), "{}", out.render());
                let query = if width == 0 {
                    None
                } else {
                    Some(
                        out.instruction_origins
                            .iter()
                            .find(|f| {
                                f.item
                                    .as_deref()
                                    .is_some_and(|item| item.ends_with("/dialect"))
                            })
                            .ok_or("no dialect function")?
                            .index,
                    )
                };
                let bytes = out.wasm.ok_or("no program")?;
                let bytes = match query {
                    Some(index) => expose_query(&bytes, index)?,
                    None => bytes,
                };
                let script = format!(
                    r"
import assert from 'node:assert/strict';
import {{ Worker }} from 'node:worker_threads';
const work = `
import assert from 'node:assert/strict';
const module = new WebAssembly.Module(new Uint8Array({bytes:?}));
const descriptors = WebAssembly.Module.imports(module);
assert.equal(descriptors.filter(i => i.module === 'hd:rt' && i.name === 'path_is_windows').length, {expected});
if ({expected}) {{
  for (const flag of [0, 1]) {{
    let calls = 0;
    const imports = {{}};
    for (const item of descriptors) {{
      (imports[item.module] ??= {{}})[item.name] = item.name === 'path_is_windows'
        ? () => {{ calls++; return flag; }}
        : () => {{ throw Error('unexpected import ' + item.module + '.' + item.name); }};
    }}
    const guest = new WebAssembly.Instance(module, imports).exports;
    guest['hd.init']();
    assert.equal(guest['hd.poll'](), flag, 'the cached result must preserve the supplied dialect');
    for (let n = 0; n < {width}; n++) {{
      assert.equal(guest.probe(), flag);
    }}
    assert.equal(calls, 1, 'both POSIX and Windows must be cached at width {width}');
  }}
}}
`;
const worker = new Worker(new URL('data:text/javascript,' + encodeURIComponent(work)));
const timer = setTimeout(() => {{ void worker.terminate(); process.exitCode = 1; }}, 10000);
worker.on('error', error => {{ console.error(error); process.exitCode = 1; }});
worker.on('exit', code => {{ clearTimeout(timer); if (code) process.exitCode = code; }});
",
                    expected = usize::from(width != 0)
                );
                let mut child = hd_testkit::node::command()
                    .args(["--input-type=module"])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()?;
                child
                    .stdin
                    .take()
                    .ok_or("Node stdin unavailable")?
                    .write_all(script.as_bytes())?;
                let result = child.wait_with_output()?;
                assert!(
                    result.status.success(),
                    "{target:?}/{level:?}/{width}: {}",
                    String::from_utf8_lossy(&result.stderr)
                );
            }
        }
    }
    Ok(())
}

#[test]
fn path_methods_follow_the_runtime_fact_without_capability_imports()
-> Result<(), Box<dyn std::error::Error>> {
    let source = include_str!("../cases/stdlib/host-path-methods-follow-the-runtime-dialect.hd");
    let mut sources = hd_project::MemorySources::default();
    sources.insert("main.hd", source);
    let store = crate::warm_store();
    let host = Host {
        std: hd_testkit::std_library(),
        sources: &sources,
        store: &store,
        clock: &NoClock,
        render_tir: &[],
        executor: Executor::Serial(SerialOrder::Priority),
    };
    for target in [hd_base::EngineTarget::V8, hd_base::EngineTarget::Wasmtime] {
        for level in [OptLevel::Dev, OptLevel::Optimized] {
            let out = hd_driver::build_packages(
                &host,
                "app",
                &Packages {
                    target,
                    level,
                    checked: true,
                    build_profile: if level == OptLevel::Optimized {
                        BuildProfile::Release
                    } else {
                        BuildProfile::Checked
                    },
                    ..Packages::default()
                },
                &Goal::Program {
                    entry: "main".into(),
                },
            );
            assert!(!out.diags.has_errors(), "{}", out.render());
            let bytes = out.wasm.ok_or("no program")?;
            let script = format!(
                r"
import assert from 'node:assert/strict';
import {{ Worker }} from 'node:worker_threads';
const work = `
import assert from 'node:assert/strict';
import {{ workerData }} from 'node:worker_threads';
const module = new WebAssembly.Module(new Uint8Array(workerData));
const descriptors = WebAssembly.Module.imports(module);
assert.ok(!descriptors.some(x => x.module === 'hd:Sys' || x.module === 'hd:Env'));
for (const flag of [0, 1]) {{
  let calls = 0;
  const imports = {{}};
  for (const entry of descriptors) {{
    (imports[entry.module] ??= {{}})[entry.name] = entry.name === 'path_is_windows'
      ? () => {{ calls++; return flag; }}
      : () => {{ throw Error('unexpected ' + entry.module + '/' + entry.name); }};
  }}
  const guest = new WebAssembly.Instance(module, imports).exports;
  guest['hd.init']();
  assert.equal(calls, 0, 'importing Path must not read the dialect');
  assert.equal(guest['hd.poll'](), flag, 'every default method must match its explicit dialect');
  assert.equal(calls, 1, 'all methods must share the one cached fact');
}}
`;
const worker = new Worker(new URL('data:text/javascript,' + encodeURIComponent(work)), {{workerData: {bytes:?}}});
const timer = setTimeout(() => {{ void worker.terminate(); process.exitCode = 1; }}, 10000);
worker.on('error', error => {{ console.error(error); process.exitCode = 1; }});
worker.on('exit', code => {{ clearTimeout(timer); if (code) process.exitCode = code; }});
"
            );
            let mut child = hd_testkit::node::command()
                .args(["--input-type=module"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()?;
            child
                .stdin
                .take()
                .ok_or("Node stdin unavailable")?
                .write_all(script.as_bytes())?;
            let result = child.wait_with_output()?;
            assert!(
                result.status.success(),
                "{target:?}/{level:?}: {}",
                String::from_utf8_lossy(&result.stderr)
            );
        }
    }
    Ok(())
}

// Exercise the committed HD case against the real core host, with both
// provider dialects under both host facts. No platform filesystem is used.
#[test]
fn provider_entry_names_do_not_depend_on_the_runtime_dialect()
-> Result<(), Box<dyn std::error::Error>> {
    let source = include_str!("../cases/stdlib/entry-names-preserve-provider-dialects.hd");
    let case = hd_testkit::stages::parse(source)?;
    let core = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../host/core.ts")
        .canonicalize()?;
    for target in [hd_base::EngineTarget::V8, hd_base::EngineTarget::Wasmtime] {
        for release in [false, true] {
            let bytes = hd_testkit::stages::program_wasm(
                &case.program,
                hd_testkit::stages::Build {
                    target,
                    release,
                    checked: true,
                    program: true,
                    ..Default::default()
                },
            )?;
            let script = format!(
                r"
import {{ Worker }} from 'node:worker_threads';
const work = `
import assert from 'node:assert/strict';
import {{ workerData }} from 'node:worker_threads';
import {{ pathToFileURL }} from 'node:url';
const {{ createCoreHost }} = await import(pathToFileURL(workerData.core));
const module = new WebAssembly.Module(new Uint8Array(workerData.bytes));
for (const sep of ['/', String.fromCharCode(92)]) {{
  let errors = '';
  const host = createCoreHost({{out(){{}},err(text){{errors += text;}}}}, {{
    module, synchronous: true, grants: {{Env: false, Sys: false}},
    deadline: performance.timeOrigin + performance.now() + 5000,
  }}, {{sep, providers: () => ({{traits: {{}}}})}});
  try {{
    const guest = new WebAssembly.Instance(module, host.imports);
    const result = await host.run(guest, 'hd.init', 'hd.poll');
    assert.equal(result.status, 0, errors);
    assert.equal(result.trapped, false, errors);
    assert.equal(result.cancelled, false, errors);
    assert.equal(errors, '');
  }} finally {{ host.close(); }}
}}
`;
const worker = new Worker(new URL('data:text/javascript,' + encodeURIComponent(work)), {{workerData: {{bytes: {bytes:?}, core: {core:?}}}}});
const timer = setTimeout(() => {{ void worker.terminate(); process.exitCode = 1; }}, 10000);
worker.on('error', error => {{ console.error(error); process.exitCode = 1; }});
worker.on('exit', code => {{ clearTimeout(timer); if (code) process.exitCode = code; }});
"
            );
            let mut child = hd_testkit::node::command()
                .args(["--experimental-strip-types", "--input-type=module"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()?;
            child
                .stdin
                .take()
                .ok_or("Node stdin unavailable")?
                .write_all(script.as_bytes())?;
            let result = child.wait_with_output()?;
            assert!(
                result.status.success(),
                "{target:?}/release={release}: {}",
                String::from_utf8_lossy(&result.stderr)
            );
        }
    }
    Ok(())
}
