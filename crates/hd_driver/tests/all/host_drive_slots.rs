//! Calls of a host's asynchronous methods, awaited, driven and dropped, on the
//! JavaScript host with providers of the tests' own. Which slots a program keeps
//! is `crates/hd_command/tests/command/tests/host_slots.hd`.
//!
//! These stay in Rust: they test the host (`host/core.ts`) as an embedder starts
//! it, without JSPI too, and builds that audit their counts (`Packages::checked`),
//! which no command makes.

use hd_testkit::stages::{Wanted, module};
use std::io::Write as _;
use std::process::Stdio;

/// trait.dyn.supertrait-methods and module.host.package.marker: the same
/// package-host fixture exercises parent drives, its own pending drive,
/// and an immediate blocking parent call in each compiler pipeline.
#[test]
fn package_host_supertraits_keep_async_and_blocking_drive_slots()
-> Result<(), Box<dyn std::error::Error>> {
    let source = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../spec/conformance/cli/host-supertrait-drive/src/main.hd"),
    )?;
    package_host_routes("host-supertraits-async-and-blocking", &source, false)
}

#[test]
fn transferred_host_arguments_survive_a_blocking_pending_call()
-> Result<(), Box<dyn std::error::Error>> {
    package_host_routes(
        "host-transferred-arguments-blocking-pending",
        include_str!("cold_blocking_host_arguments.hd"),
        true,
    )
}

fn package_host_routes(
    name: &str,
    source: &str,
    jspi: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    package_host_routes_with_provider(name, source, jspi, None)
}

fn package_host_routes_with_provider(
    name: &str,
    source: &str,
    jspi: bool,
    provider: Option<&str>,
) -> Result<(), Box<dyn std::error::Error>> {
    let root = hd_base::path::canonicalize(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."),
    )?;
    let fixture = root.join("spec/conformance/cli/host-supertrait-drive");
    let scratch = hd_testkit::Scratch::new(env!("CARGO_TARGET_TMPDIR"), name);
    let provider_path = if let Some(provider) = provider {
        let path = scratch.join("provider.mjs");
        std::fs::write(&path, provider)?;
        path
    } else {
        fixture.join("provider.ts")
    };
    for build in ["dev", "dev checked", "release", "release checked"] {
        let wasm = module(&Wanted {
            files: &[("main.hd", source)],
            build,
            hosts: &["main.Child"],
            ..Wanted::default()
        });
        wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
            .validate_all(&wasm)?;
        let said = hd_host_abi::schema::module_metadata(&wasm)?;
        let contract = said.contract.ok_or("no host contract")?;
        assert_eq!(contract.interfaces.len(), 1);
        let interface = &contract.interfaces[0];
        assert_eq!(interface.identity.trait_path, "main.Child");
        assert_eq!(interface.methods.len(), 2, "own and inherited methods");
        let wasm_path = scratch.join("main.wasm");
        let glue_path = scratch.join("main.host.mjs");
        std::fs::write(&wasm_path, wasm)?;
        let tables = hd_host_abi::c::encode(&said.c_tables);
        let glue = hd_stages::testing::host_abi().javascript(&contract.encode(), &tables)?;
        std::fs::write(&glue_path, glue)?;
        let script = format!(
            r"
import {{ readFileSync }} from 'node:fs';
import {{ pathToFileURL }} from 'node:url';
const root = pathToFileURL({root:?} + '/');
const {{ createCoreHost }} = await import(new URL('host/core.ts', root));
const {{ cycleReport }} = await import(new URL('host/checked-report.ts', root));
const {{ createPackageRuntime }} = await import(new URL('host/package-providers.ts', root));
const generated = await import(pathToFileURL({glue_path:?}));
// Exercise hosts without JSPI explicitly: Node 26 enables it by default.
if (!{jspi}) {{
  Object.defineProperties(WebAssembly, {{ Suspending: {{ value: undefined }}, promising: {{ value: undefined }} }});
}}
const {{ default: provider }} = await import(pathToFileURL({provider_path:?}));
const module = new WebAssembly.Module(readFileSync({wasm_path:?}));
let diagnostics = '';
const host = createCoreHost({{out: text => process.stdout.write(text), err: text => {{ diagnostics += text; }} }}, {{
  module, createPackageRuntime, grants: {{Console: true, 'pkg.main.Child': true}},
  packageBindings: runtime => generated.bind(runtime, new Map([[{module_name:?}, provider]])),
}});
try {{
  const instance = new WebAssembly.Instance(module, host.imports);
  const result = await host.run(instance, 'hd.init', 'hd.poll');
  if (result.trapped || result.status !== 0) throw Error(JSON.stringify({{result, diagnostics}}));
  // Checked reporting is an audit message; reject every other diagnostic.
  if (diagnostics !== (cycleReport(module, instance) ?? '')) throw Error(diagnostics);
}} finally {{ host.close(); }}
",
            root = root.to_string_lossy(),
            provider_path = provider_path.to_string_lossy(),
            glue_path = glue_path.to_string_lossy(),
            wasm_path = wasm_path.to_string_lossy(),
            module_name = interface.module
        );
        // cost: one Node process per fixed build mode, never per accumulated entry.
        let mut command = hd_testkit::node::command();
        let ran = command
            .args(["--input-type=module", "-e", &script])
            .output()?;
        assert!(
            ran.status.success(),
            "{build}: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
        assert_eq!(String::from_utf8(ran.stdout)?, "35 7 35\n", "{build}");
        assert!(
            ran.stderr.is_empty(),
            "{}",
            String::from_utf8_lossy(&ran.stderr)
        );
    }
    Ok(())
}

#[test]
fn opaque_noncopy_host_argument_survives_pending() -> Result<(), Box<dyn std::error::Error>> {
    package_host_routes_with_provider(
        "host-borrowed-collection-noncopy-pending",
        include_str!("cold_opaque_host_collection.hd"),
        false,
        Some(
            r"
export default {
  parent(label, values) {
    if (!label || values.join(',') !== 'one') throw Error('parent arguments lost');
    return 35;
  },
  async child(label, values) {
    await new Promise(resolve => setTimeout(resolve, 0));
    if (label !== 'pending35' || values.join(',') !== 'one') {
      throw Error('pending borrowed collection changed');
    }
    return 7;
  },
};
",
        ),
    )
}

/// module.rt.drop.glue and fn.suspension.hold: a std-only Drop record
/// transfers its inline payload to the host leaf, which runs its hooks.
#[test]
fn std_drop_host_arguments_cleanup_pending_ready_and_cancelled()
-> Result<(), Box<dyn std::error::Error>> {
    let source = include_str!("../programs/checks/host_drop.hd");
    let core = hd_base::path::canonicalize(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../host/core.ts"),
    )?;
    let wire = core.with_file_name("wire.ts");
    let scratch = hd_testkit::Scratch::new(env!("CARGO_TARGET_TMPDIR"), "host-drop-arguments");
    let wasm_path = scratch.join("main.wasm");
    for build in ["std", "std checked", "std release", "std release checked"] {
        let wasm = module(&Wanted {
            files: &[("main.hd", source)],
            build,
            profile: &["std.rt_tests.stage_case.Child"],
            ..Wanted::default()
        });
        std::fs::write(&wasm_path, &wasm)?;
        let script = format!(
            r"
import {{ readFileSync }} from 'node:fs';
import {{ pathToFileURL }} from 'node:url';
const {{ createCoreHost }} = await import(pathToFileURL({core:?}));
const {{ Dec }} = await import(pathToFileURL({wire:?}));
let instance;
let calls = 0;
let finishes = 0;
let inspections = 0;
const values = new Map();
const host = createCoreHost({{out(){{}},err(text){{process.stderr.write(text)}}}}, {{
  providers: ({{put,Enc,pending,finish}}) => ({{
    'hd:Child': {{
      inspect: len => {{
        const value = new Dec(new Uint8Array(instance.exports['hd.x'].buffer, 0, len)).str();
        if (JSON.parse(value).join(',') !== 'one') throw Error('synchronous argument changed');
        inspections++;
        return put(new Enc().leb(7));
      }},
      'child.start': len => {{
        const value = new Dec(new Uint8Array(instance.exports['hd.x'].buffer, 0, len)).str();
        const valuesSeen = JSON.parse(value).join(',');
        if (valuesSeen !== 'one' && valuesSeen !== 'ready') throw Error('cold argument changed');
        calls++;
        if (valuesSeen === 'ready') return [0, put(new Enc().leb(7))];
        const state = pending({{at: performance.now() + 1, done: null}});
        values.set(state[1], value);
        return state;
      }},
      'child.finish': handle => {{
        finish(handle);
        const value = values.get(handle);
        values.delete(handle);
        if (JSON.parse(value).join(',') !== 'one') throw Error('pending argument changed');
        finishes++;
        return put(new Enc().leb(7));
      }},
    }},
  }}),
}});
try {{
  instance = new WebAssembly.Instance(new WebAssembly.Module(readFileSync({wasm_path:?})), host.imports);
  const result = await host.run(instance,'hd.init','hd.poll');
  if (result.trapped || result.status !== 0) throw Error(JSON.stringify(result));
  if (calls !== 4 || finishes !== 2 || inspections !== 1) throw Error('wrong host call totals');
}} finally {{ host.close(); }}
",
            core = core.to_string_lossy(),
            wire = wire.to_string_lossy(),
            wasm_path = wasm_path.to_string_lossy()
        );
        // cost: one Node process per fixed build modes, never accumulated state.
        let ran = hd_testkit::node::command()
            .args(["--input-type=module", "-e", &script])
            .output()?;
        assert!(
            ran.status.success(),
            "{build}: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
    }
    Ok(())
}

/// trait.dyn.supertrait-methods also applies to an embedding's runtime
/// profile: its Child module supplies both inherited and own methods.
#[test]
fn profile_supertraits_keep_async_and_blocking_drive_slots()
-> Result<(), Box<dyn std::error::Error>> {
    let source = include_str!("programs/supertraits.hd");
    let core = hd_base::path::canonicalize(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../host/core.ts"),
    )?;
    for build in ["dev", "release"] {
        let wasm = module(&Wanted {
            files: &[("main.hd", source)],
            build,
            profile: &["app.main.Child"],
            ..Wanted::default()
        });
        let script = format!(
            r"
import {{ pathToFileURL }} from 'node:url';
const {{ createCoreHost }} = await import(pathToFileURL({core:?}));
const host = createCoreHost({{out(){{}},err(text){{process.stderr.write(text)}}}}, {{providers: ({{put,Enc}}) => ({{
  'hd:Child': {{
    'parent.start': () => [0,put(new Enc().leb(35))], 'parent.finish': () => put(new Enc().leb(35)),
    'child.start': () => [0,put(new Enc().leb(7))], 'child.finish': () => put(new Enc().leb(7)),
  }}
}})}});
try {{
 const instance = new WebAssembly.Instance(new WebAssembly.Module(new Uint8Array({wasm:?})), host.imports);
 const result = await host.run(instance,'hd.init','hd.poll');
 if (result.trapped || result.status !== 0) throw Error(JSON.stringify(result));
}} finally {{ host.close(); }}
"
        );
        // cost: one Node process for each of two fixed compiler modes.
        // Stream the generated Wasm/JavaScript rather than putting it in argv:
        // Linux limits each individual argument independently of ARG_MAX.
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
        let ran = child.wait_with_output()?;
        assert!(
            ran.status.success(),
            "{build}: {}",
            String::from_utf8_lossy(&ran.stderr)
        );
    }
    Ok(())
}
