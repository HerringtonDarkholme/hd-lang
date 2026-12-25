//! Wide signatures and value storage use the shadow stack
//! (`crates/hd_wasm/DESIGN.md` §23.29). A value lays out as its flattened
//! Wasm values, so a function that takes or returns a struct of a
//! thousand fields would have a thousand parameters or results, more than
//! V8 accepts. Before encoding, every signature with more than [`WIDTH`]
//! parameters or more than [`WIDTH`] results changes, as clang's and
//! Rust's wasm32 `byval` and `sret` do:
//!
//! - wide parameters become one `i32`, the address of a frame on the
//!   shadow stack that holds each argument in order, in 8-byte scalar or
//!   naturally aligned 16-byte vector slots;
//!   the callee loads them all into locals before anything else runs, so
//!   a suspending callee keeps them in its own frame from then on;
//! - wide results become no results, and the function takes the frame's
//!   address as its last parameter; it stores each result in the frame's
//!   slots just before it returns.
//!
//! The caller reserves the frame below the stack pointer, writes the
//! arguments, calls, reads the results and gives the frame back. Every
//! function, `call` and `call_indirect` of a wide signature changes the
//! same way, so instances, closures, adapters, vtable slots and
//! runtime helpers agree without knowing of it; a function under the bound
//! never touches the stack pointer. The moves copy bits only: an
//! argument's or result's counts move through the frame as through Wasm
//! values, and the frame itself is never allocated or counted.

use crate::op::Op as I;
use wasm_encoder::BlockType;

use crate::module::{Func, Global, Ins, Sym, Val};

/// Writes `ins` to `out`, with the code `restore` writes before it where
/// it leaves the function: a `return`, or a branch to the function's own
/// label at `depth`, conditional and table branches included. `depth`
/// follows the blocks `ins` opens and closes; `selector` is an `i32`
/// local that holds a branch's condition or index around the restore.
pub(crate) fn exit(
    f: &Func,
    ins: Ins,
    depth: &mut u32,
    selector: u32,
    restore: &impl Fn(&mut Vec<Ins>),
    out: &mut Vec<Ins>,
) {
    match ins {
        Ins::Op(I::Return) => {
            restore(out);
            out.push(ins);
        }
        Ins::Op(I::Br(d)) if d == *depth => {
            restore(out);
            out.push(ins);
        }
        Ins::Op(I::BrIf(d)) if d == *depth => {
            // Preserve the branch payload below the selector; no
            // branch crosses the temporary if's operand-stack floor.
            out.push(Ins::Op(I::LocalTee(selector)));
            out.push(Ins::Op(I::If(BlockType::Empty)));
            restore(out);
            out.push(Ins::Op(I::End));
            out.push(Ins::Op(I::LocalGet(selector)));
            out.push(ins);
        }
        Ins::Op(I::BrTable(id, default))
            if default == *depth || f.label_list(id).contains(depth) =>
        {
            let labels = f.label_list(id);
            out.push(Ins::Op(I::LocalSet(selector)));
            out.push(Ins::Op(I::I32Const(0)));
            for (k, &label) in labels.iter().enumerate() {
                if label == *depth {
                    out.push(Ins::Op(I::LocalGet(selector)));
                    out.push(Ins::Op(I::I32Const(i32::try_from(k).expect("labels"))));
                    out.push(Ins::Op(I::I32Eq));
                    out.push(Ins::Op(I::I32Or));
                }
            }
            if default == *depth {
                out.push(Ins::Op(I::LocalGet(selector)));
                out.push(Ins::Op(I::I32Const(
                    i32::try_from(labels.len()).expect("labels"),
                )));
                out.push(Ins::Op(I::I32GeU));
                out.push(Ins::Op(I::I32Or));
            }
            out.push(Ins::Op(I::If(BlockType::Empty)));
            restore(out);
            out.push(Ins::Op(I::End));
            out.push(Ins::Op(I::LocalGet(selector)));
            out.push(ins);
        }
        Ins::Op(I::Block(_) | I::Loop(_) | I::If(_)) => {
            *depth += 1;
            out.push(ins);
        }
        Ins::Op(I::End) => {
            *depth -= 1;
            out.push(ins);
        }
        _ => out.push(ins),
    }
}

/// Reserves a frame of `size` bytes on the local stack (§23.38) at the
/// entry of `f`, whose address local `base` holds, and gives it back at
/// every exit. The shared heap-memory region is checked before each
/// reservation; the allocator cannot consume its pages.
pub fn locals_frame(f: &mut Func, base: u32, size: u32) {
    let (out, size) = frame_enter(f, base, size);
    let selector = f.local(Val::I32);
    let top = f.intern_global(Global::Stack);
    let (size_const, add) = (addr(f, I::I32Const(size)), addr(f, I::I32Add));
    let restore = |out: &mut Vec<Ins>| {
        out.extend([
            Ins::Op(I::LocalGet(base)),
            size_const,
            add,
            Ins::GlobalSet(top),
        ]);
    };
    let mut depth = 0;
    f.rewrite(out, |f, _, ins, out| {
        exit(f, ins, &mut depth, selector, &restore, out);
    });
    let mut tail = Vec::new();
    restore(&mut tail);
    f.append_root(tail);
}

/// The entry of a frame of `size` bytes on the local stack (§23.38),
/// its address set in local `base`: [`locals_frame`]'s prologue, and the
/// size as an `i32.const` takes it. O(1) code.
pub fn frame_enter(f: &mut Func, base: u32, size: u32) -> (Vec<Ins>, i32) {
    let size = size.cast_signed();
    let bytes = addr(f, I::I32Const(size));
    (enter(f, base, &[bytes]), size)
}

/// Check available bytes before subtraction so a large frame cannot wrap.
fn enter(f: &mut Func, base: u32, size: &[Ins]) -> Vec<Ins> {
    let top = f.intern_global(Global::Stack);
    let limit = f.intern_global(Global::StackLimit);
    let panic = f.intern(Sym::Helper(crate::rt::Helper::Panic(
        "stack-exhausted: the call stack ran out; check for recursion that never ends".into(),
    )));
    let mut out = vec![
        Ins::GlobalGet(top),
        Ins::GlobalGet(limit),
        addr(f, I::I32Sub),
    ];
    out.extend_from_slice(size);
    out.extend([
        addr(f, I::I32LtU),
        Ins::Op(I::If(BlockType::Empty)),
        Ins::Call(panic, crate::module::Site::at(f.at)),
        Ins::Op(I::Unreachable),
        Ins::Op(I::End),
        Ins::GlobalGet(top),
    ]);
    out.extend_from_slice(size);
    out.extend([
        addr(f, I::I32Sub),
        Ins::Op(I::LocalTee(base)),
        Ins::GlobalSet(top),
    ]);
    out
}

/// Address instruction `i`, in its `i32` form, on `f`'s address class
/// ([`crate::module::addr_op`]): the stack pointer and every frame base
/// are addresses.
fn addr(f: &Func, i: I) -> Ins {
    Ins::Op(crate::module::addr_op(f.target, i))
}
