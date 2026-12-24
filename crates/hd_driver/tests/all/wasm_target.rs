//! The Wasm target is one parameter of a build (`types.usize.targets`):
//! the run's type pool carries it to const evaluation, literal and pattern
//! ranges, and its name is in the toolchain key, so a Wasm64 check is never
//! served a Wasm32 result from the same store.
use hd_base::SliceSort as _;
use hd_driver::{Goal, Packages, WasmTarget, build_packages};

fn codes(store: &hd_cache::MemoryStore, target: WasmTarget) -> Vec<String> {
    let mut sources = hd_project::MemorySources::default();
    sources.insert("main.hd", include_str!("programs/wasm_target/widths.hd"));
    let host = hd_testkit::serial_host(&sources, store);
    let packages = Packages {
        wasm_target: target,
        ..Packages::default()
    };
    let out = build_packages(&host, "app", &packages, &Goal::Analyze);
    let mut codes: Vec<String> = out
        .render()
        .lines()
        .filter_map(|line| line.split(": ").nth(2).map(str::to_owned))
        .collect();
    codes.sort_stable();
    codes
}

#[test]
fn usize_values_past_u32_fit_only_on_wasm64() {
    let store = hd_cache::MemoryStore::default();
    let narrow = codes(&store, WasmTarget::Wasm32);
    assert_eq!(
        narrow,
        [
            "const-evaluation-failed",
            "const-evaluation-failed",
            "integer-literal-range",
            "integer-literal-range",
            "unreachable-match-arm",
        ],
        "each value past 2^32 - 1 is out of a Wasm32 usize's range"
    );
    // The same store: a Wasm64 build keys its own entries.
    assert_eq!(codes(&store, WasmTarget::Wasm64), Vec::<String>::new());
    assert_eq!(codes(&store, WasmTarget::Wasm32), narrow);
}
