//! One table answers what each rule asks of an instruction (#3302).
use hd_wasm::testing::module::{HEAP, Ins, mem};
use hd_wasm::testing::op::Op as I;
use hd_wasm::testing::opt::facts::{ACCESSES_IN_BOUNDS, clobbers, facts, op_facts};

/// A load is rule 15's to take back, under the named policy, but no
/// retain and release pair across it (rule 25): it reads what a count
/// writes. A division may trap, so neither takes it.
#[test]
fn a_load_is_removable_but_holds_its_counts() {
    const { assert!(ACCESSES_IN_BOUNDS) };
    let load = op_facts(I::I32Load(mem(HEAP, 0, 2)));
    assert_eq!(load.pure(), Some(1));
    assert!(!load.keeps_counts());
    let div = op_facts(I::I32DivU);
    assert!(div.traps());
    assert_eq!(div.pure(), None);
    assert!(!div.keeps_counts());
    let add = op_facts(I::I32Add);
    assert_eq!(add.pure(), Some(2));
    assert!(add.keeps_counts());
    assert!(add.frame_only());
    // `memory.size` reads no count; `memory.grow` changes memory.
    assert!(op_facts(I::MemorySize(0)).keeps_counts());
    assert!(!op_facts(I::MemoryGrow(0)).keeps_counts());
    assert_eq!(op_facts(I::MemoryGrow(0)).pure(), None);
}

/// A write of a local or a global, or a call when it reads a global,
/// changes what a push reads; a write of another does not.
#[test]
fn a_push_is_clobbered_by_a_write_of_its_place() {
    let get = op_facts(I::LocalGet(3));
    assert!(clobbers(get, op_facts(I::LocalSet(3))));
    assert!(clobbers(get, op_facts(I::LocalTee(3))));
    assert!(!clobbers(get, op_facts(I::LocalSet(4))));
    let call = facts(&Ins::Call(
        hd_wasm::testing::module::SymId(0),
        hd_wasm::testing::module::Site::default(),
    ));
    assert!(!clobbers(get, call));
    assert!(call.writes_memory() && call.traps() && !call.frame_only());
}

/// Every plain instruction the verifier reads has the stack effect the
/// optimizer reads, and control has none: they are one table.
#[test]
fn control_has_no_straight_line_effect() {
    for op in [
        I::Block(wasm_encoder::BlockType::Empty),
        I::Br(0),
        I::End,
        I::Unreachable,
    ] {
        let f = op_facts(op);
        assert!(f.ends_run());
        assert_eq!(f.pops_pushes(), None);
    }
    assert!(op_facts(I::Unreachable).traps());
    assert!(!op_facts(I::Loop(wasm_encoder::BlockType::Empty)).frame_only());
    assert!(op_facts(I::Br(0)).frame_only());
    assert!(op_facts(I::I32LtU).pushes_bool());
    assert_eq!(op_facts(I::I64MulWideU).pops_pushes(), Some((2, 2)));
}
