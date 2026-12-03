//! #2573: repeated boundary returns share default-method collection per
//! interned handle type, independently of provider/supertrait traversal.

use std::fmt::Write as _;

use hd_driver::{Executor, Goal, Host, HostPackage, NoClock, Packages};
use hd_mono::work::count_dyn_work;
use hd_project::MemorySources;
use hd_sched::SerialOrder;

const METHODS: u64 = 4;

// module.host.package.not-generic rules out generic handle declarations.
// These two nominal handles instead instantiate their ordinary generic
// supertrait at distinct types, so inherited instances must stay distinct.

fn source(returns: usize, second: Option<&str>) -> String {
    let mut source = String::from(
        "pub trait Base[T]:\n    fn base(&self) -> T\n    fn default_base(&self) -> T: self.base()\n\n\
         pub trait Handle < Base[i32]:\n    fn own(&self) -> i32\n    fn default_own(&self) -> i32: self.own()\n\n\
         pub trait Other < Base[u32]:\n    fn own(&self) -> u32\n    fn default_own(&self) -> u32: self.own()\n\n\
         @host\npub trait Factory:\n",
    );
    for i in 0..returns {
        let _ = writeln!(source, "    fn get_{i}(&self) -> *mut dyn Handle");
    }
    if let Some(second) = second {
        for i in 0..returns {
            let _ = writeln!(source, "    fn other_{i}(&self) -> *mut dyn {second}");
        }
    }
    source.push_str("\npub fn main() -> void $ Factory:\n    _ := $.use(Factory).get_0()\n");
    source
}

fn counted(source: &str) -> Result<u64, String> {
    let mut sources = MemorySources::default();
    sources.insert("main.hd", source);
    let declarations = hd_project::parse_manifest("[host]\n\"main.Factory\" = \"provider.ts\"\n")
        .map_err(|error| format!("manifest: {error:?}"))?
        .host;
    let store = hd_cache::MemoryStore::default();
    let host = Host {
        std: hd_testkit::std_library(),
        render_tir: &[],
        sources: &sources,
        store: &store,
        clock: &NoClock,
        executor: Executor::Serial(SerialOrder::Priority),
    };
    let packages = Packages {
        host_packages: vec![HostPackage {
            package: 0,
            identity: "host-defaults-work".into(),
            versioned_source: None,
            manifest: "hd.toml".into(),
            declarations,
        }],
        ..Packages::default()
    };
    let (out, work) = count_dyn_work(|| {
        hd_driver::build_packages(
            &host,
            "app",
            &packages,
            &Goal::Program {
                entry: "main".into(),
            },
        )
    });
    if out.diags.has_errors() {
        return Err(out.render());
    }
    let wasm = out.wasm.ok_or("no module")?;
    wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all())
        .validate_all(&wasm)
        .map_err(|error| error.to_string())?;
    Ok(work.host_defaults)
}

#[test]
fn repeated_returns_collect_each_handle_tree_once() -> Result<(), String> {
    for width in [1, 8, 64] {
        let one = counted(&source(width, None))?;
        let nominal = counted(&source(width, Some("Other")))?;
        assert_eq!(one, METHODS, "{width} returns of one handle");
        assert_eq!(
            nominal,
            2 * METHODS,
            "{width} returns of two nominal handles"
        );
        println!("returns={width}: one={one}, two={nominal}");
    }
    Ok(())
}
