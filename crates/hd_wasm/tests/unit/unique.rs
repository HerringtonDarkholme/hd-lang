//! Exercise the real list/map COW helpers through both count-inlining modes.

use hd_base::Hash128;
use hd_wasm::testing::map::Entry;
use hd_wasm::testing::module::{HEADER, HEAP, Import, Module, Sym, Val, mem};
use hd_wasm::testing::op::Op as I;
use hd_wasm::testing::rt::{Counted, Elem, Helper};
use hd_wasm::views::CountAction;

fn query_module(checked: bool) -> hd_wasm::MappedModule {
    let mut m = Module::default();
    m.facts_mut().optimized = true;
    m.facts_mut().inline_counts = true;
    m.facts_mut().track_origins = true;
    if checked {
        let observe = Hash128(29_580);
        m.facts_mut().runtime.checked = Some(hd_wasm::Checked {
            live: Hash128(0),
            audit: Hash128(0),
            retained: Hash128(0),
            released: Hash128(0),
            observe_unique: observe,
            unique_checks: Hash128(0),
            no_op_counts: Hash128(0),
            skipped_test: Hash128(0),
            skipped_tests: Hash128(0),
            report: None,
        });
        let mut f = m.func("observe_unique", vec![Val::I32], vec![Val::I32]);
        f.get(0);
        f.call(Sym::Import(Import::new(
            "test",
            "observe",
            &[Val::I32],
            &[Val::I32],
        )));
        m.define(Sym::Inst(observe), f);
    }
    let elem = Elem {
        size: 0,
        leaves: vec![],
        counted: Counted::None,
        parts: vec![],
        cyclic: false,
        leaf: false,
    };
    let entry = Entry {
        size: 0,
        leaves: vec![],
        keys: 0,
        key_counted: Counted::None,
        val_counted: Counted::None,
        cyclic: false,
    };
    for (i, (name, make, unique)) in [
        (
            "list",
            Helper::ListBuf { elem: elem.clone() },
            Helper::ListUnique { elem },
        ),
        (
            "map",
            Helper::MapTable {
                entry: entry.clone(),
            },
            Helper::MapUnique { entry },
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let mut f = m.func(format!("make_{name}"), vec![], vec![Val::I32]);
        f.i32(0);
        if name == "map" {
            f.op(I::I64Const(71));
        }
        f.helper(make);
        let key = Sym::Inst(Hash128(29_581 + i as u128 * 2));
        m.define(key.clone(), f);
        m.export(format!("make_{name}"), key);
        let mut f = m.func(format!("query_{name}"), vec![Val::I32], vec![Val::I32]);
        f.origins = Some(Vec::new());
        f.set_origin_source_len(1);
        f.origin_at = Some(0);
        f.origin_root = Some(0);
        f.origin_item = Some(format!("query_{name}"));
        f.reason = Some(hd_tir::own::Reason::Stored);
        let start = f.body.len();
        f.get(0);
        f.helper(unique);
        f.note_count(start, 1, CountAction::Unique, name, f.reason);
        let key = Sym::Inst(Hash128(29_582 + i as u128 * 2));
        m.define(key.clone(), f);
        m.export(format!("query_{name}"), key);
    }
    let mut f = m.func("set_count", vec![Val::I32; 2], vec![]);
    f.get(0);
    f.u32(HEADER);
    f.op(I::I32Sub);
    f.get(1);
    f.op(I::I32Store(mem(HEAP, 0, 2)));
    let key = Sym::Inst(Hash128(29_585));
    m.define(key.clone(), f);
    m.export("set_count", key);
    m.finish_with_origins().expect("uniqueness module")
}

#[test]
fn unique_queries_preserve_null_static_unique_shared_and_checked_behavior() {
    for checked in [false, true] {
        let mapped = query_module(checked);
        wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
            .validate_all(&mapped.wasm)
            .expect("valid uniqueness module");
        for name in ["query_list", "query_map"] {
            let function = mapped
                .functions
                .iter()
                .find(|f| f.name == name)
                .expect("query");
            assert_eq!(
                function.counts.len(),
                1,
                "one source query, not guard plus fallback"
            );
            assert_eq!(function.counts[0].action, CountAction::Unique);
            assert_eq!(function.counts[0].origin, Some(0));
        }
        let script = format!(
            "const bytes = new Uint8Array({:?});\nconst checked = {checked};\n",
            mapped.wasm
        ) + r"
import assert from 'node:assert/strict';
let observed = [];
const imports = {};
for (const item of WebAssembly.Module.imports(new WebAssembly.Module(bytes))) {
  (imports[item.module] ??= {})[item.name] = item.name === 'hash_seed' ? () => 0n
    : item.name === 'observe' ? n => { observed.push(n); return n; }
    : () => { throw Error('unexpected import '+item.name); };
}
const api = new WebAssembly.Instance(new WebAssembly.Module(bytes), imports).exports;
for (const kind of ['list', 'map']) {
  const query = api['query_'+kind];
  for (const count of [0, 1, 2, 17]) {
    const original = api['make_'+kind]();
    api.set_count(original, count);
    observed = [];
    const result = query(original);
    assert.equal(result === original, count === 1, kind+' count '+count);
    assert.deepEqual(observed, checked ? [count] : [], 'one checked observation including fallback');
  }
  observed = [];
  assert.throws(() => query(0), WebAssembly.RuntimeError, 'null retains its original header-load trap');
  assert.deepEqual(observed, []);
}
";
        let mut command = hd_testkit::node::command();
        command.args(["--input-type=module", "-e", &script]);
        let output = hd_testkit::cdylib::output_within(command, std::time::Duration::from_secs(5))
            .expect("bounded uniqueness execution");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
