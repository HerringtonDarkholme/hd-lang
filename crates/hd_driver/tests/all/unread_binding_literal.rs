//! A top-level binding's constant list is static data
//! (`crates/hd_wasm/src/emit/list.rs`), which the link places only when
//! code reads the binding (`Module::binding_literal`): an unread table in
//! a module every program reaches, as `std.hash` is, leaves the program's
//! bytes as they were without it. Both builds also run.

use hd_cache::MemoryStore;
use hd_driver::{BuildProfile, Executor, Goal, Host, NoClock, OptLevel, Packages, build_packages};
use hd_project::MemorySources;
use hd_sched::SerialOrder;

const PROGRAM: &str = "\
let read_table: List[u32] = [0x11111111, 0x22222222, 0x33333333, 0x44444444]
let unread_table: List[u32] = [0x55555555, 0x55555555, 0x55555555, 0x55555555, 0x55555555, 0x55555555]

fn look(index: usize) -> u32:
    read_table[index & 3]

pub fn main() -> void $ Console:
    println(\"${look(2)}\")
";

fn wasm(program: &str, level: OptLevel, profile: BuildProfile) -> Vec<u8> {
    let mut src = MemorySources::default();
    src.insert("main.hd", program);
    let store = MemoryStore::default();
    let host = Host {
        render_tir: &[],
        std: hd_testkit::std_library(),
        sources: &src,
        store: &store,
        clock: &NoClock,
        executor: Executor::Serial(SerialOrder::Priority),
    };
    let packages = Packages {
        level,
        build_profile: profile,
        ..Packages::default()
    };
    let goal = Goal::Program {
        entry: "main".into(),
    };
    let out = build_packages(&host, "app", &packages, &goal);
    assert!(out.diags.is_empty(), "{}", out.render());
    out.wasm.expect("wasm")
}

fn data(wasm: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for payload in wasmparser::Parser::new(0).parse_all(wasm) {
        if let wasmparser::Payload::DataSection(s) = payload.expect("payload") {
            for d in s {
                bytes.extend_from_slice(d.expect("data").data);
            }
        }
    }
    bytes
}

fn holds(data: &[u8], word: u32) -> bool {
    data.windows(4).any(|w| w == word.to_le_bytes())
}

#[test]
fn an_unread_binding_literal_leaves_its_bytes_out() {
    for (level, profile) in [
        (OptLevel::Dev, BuildProfile::Checked),
        (OptLevel::Optimized, BuildProfile::Release),
    ] {
        let built = wasm(PROGRAM, level, profile);
        let data = data(&built);
        assert!(holds(&data, 0x2222_2222), "{level:?}: the read table");
        assert!(!holds(&data, 0x5555_5555), "{level:?}: the unread table");
        let ran = super::release_profile_run::run_wasm("unread-binding-literal", &built);
        assert!(
            ran.status.success(),
            "{}",
            String::from_utf8_lossy(&ran.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&ran.stdout), "858993459\n");
        // The same program without the table, its lines kept: the same bytes.
        let line = PROGRAM.lines().nth(1).expect("the unread table");
        let without = PROGRAM.replace(line, "# no table");
        assert_eq!(
            wasm(&without, level, profile),
            built,
            "{level:?}: no other change"
        );
    }
}
