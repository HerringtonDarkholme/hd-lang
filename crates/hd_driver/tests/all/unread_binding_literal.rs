//! A top-level binding's constant list is static data
//! (`module.init.constant`, `crates/hd_wasm/src/emit/const_value.rs`),
//! which the link places only when
//! code reads the binding (`Module::binding_literal`): an unread table in
//! a module every program reaches, as `std.hash` is, leaves the program's
//! bytes as they were without it. Both builds also run.

use hd_cache::MemoryStore;
use hd_driver::{BuildProfile, Goal, OptLevel, Packages, build_packages};
use hd_project::MemorySources;

const PROGRAM: &str = include_str!("programs/unread_binding_literal/with_table.hd");
const WITHOUT_TABLE: &str = include_str!("programs/unread_binding_literal/without_table.hd");

fn wasm(program: &str, level: OptLevel, profile: BuildProfile) -> Vec<u8> {
    wasm_with(program, level, profile, false)
}

fn wasm_with(program: &str, level: OptLevel, profile: BuildProfile, origins: bool) -> Vec<u8> {
    let mut src = MemorySources::default();
    src.insert("main.hd", program);
    let store = MemoryStore::default();
    let host = hd_testkit::serial_host(&src, &store);
    let packages = Packages {
        level,
        build_profile: profile,
        instruction_origins: origins,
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
        assert_eq!(
            wasm(WITHOUT_TABLE, level, profile),
            built,
            "{level:?}: no other change"
        );
    }
}

/// std's CRC-32 tables, which std's unit stores at its cycle's first init
/// (`serde`'s, which `parse` reaches): no linked function reads them, so
/// the link drops that store and places none of their values (dead data,
/// as LLVM's `GlobalDCE` drops a global nothing names), and the instruction
/// origins, which name each function's static data, name none of them.
#[test]
fn a_std_table_no_linked_function_reads_leaves_its_values_out() {
    let program = include_str!("programs/unread_binding_literal/std_table_unread.hd");
    for (level, profile) in [
        (OptLevel::Dev, BuildProfile::Checked),
        (OptLevel::Optimized, BuildProfile::Release),
    ] {
        let built = wasm_with(program, level, profile, true);
        assert!(
            !holds(&data(&built), 0x7707_3096),
            "{level:?}: CRC-32 table 0's entry 1"
        );
        let ran = super::release_profile_run::run_wasm("unread-binding-literal-std", &built);
        assert!(
            ran.status.success(),
            "{}",
            String::from_utf8_lossy(&ran.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&ran.stdout), "[1]\n");
    }
}
