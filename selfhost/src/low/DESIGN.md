# Native Code From TIR

Proposal, 2026-12-29; domain: compiler internals; direction set by the owner
("we have new backend and don't mix wasm decisions").

## The Proposal

Native code no longer goes through Wasm. A new step lowers TIR to a small
low-level IR, `low`, and QBE's input is written from it. Wasm is a separate
backend for Node and the browser.

```text
today     TIR -> Wasm units -> Wasm link -> wasm_opt -> Wasm to QBE -> QBE
proposed  TIR -> low -> QBE                       (native)
          TIR -> Wasm units -> link -> wasm_opt   (Node, browser)
```

`low` is a function of basic blocks over typed values, as Cranelift's CLIF
and Rust's `rustc_codegen_ssa` builder see one:

```text
function sum(ptr %xs) -> i64
b0:  %len = load.i64 %xs + 8
     %data = load.ptr %xs
     jump b1(0, 0)
b1(i64 %i, i64 %acc):
     branch %i <u %len, b2, b3
...
```

**What `low` may not hold:** an operand stack, locals to get and set, `br`
depths, Wasm traps, table numbers, memory indices, an address width.

## Rules

- **Decisions are made once, in lowering**: layouts, where counts go, how a
  suspending body is split, what a panic does.
- **An address is `ptr`.** The target gives its width; no code adds or wraps
  one as an i32.
- **A call names a function or a value.** How an indirect call is checked is
  the backend's own choice.
- **Facts travel with instructions**: no alias, never written again, seldom
  taken, in range. QBE's reader uses them; a backend may ignore them.
- **Optimizations run on TIR**, never on a backend's own form.

## Open Points, With What I Will Do Unless Told Otherwise

1. **Pointer width in memory.** Objects hold 32-bit references today. Keep
   them as offsets from the heap's base at first, so layouts, std and the
   host boundary stay as they are; measure 64-bit pointers afterwards.
2. **The runtime functions** (allocation, release, tasks) are written as Wasm
   instructions today. Write them in hd or in `low` once, never per backend.
3. **The Wasm backend moves onto `low` too**, after native has. Until then
   two lowerings exist, so the time between is kept short.

## Steps

Each step runs its programs on both engines and compares the output.

1. `low`, its verifier and its text; QBE's input from it; functions of
   integers, floats, branches and direct calls.
2. Memory: structs, enums, lists, strings, bounds checks and panics.
3. Counts, drops and the runtime functions.
4. Closures, trait values, providers and host calls.
5. Suspension and threads.
6. Conformance in all modes on native; the old route (Wasm to QBE for hd's
   own programs) is deleted.

A package that ships as Wasm keeps `selfhost/src/qbe`'s reader only if
something still loads one; the compiler's own stages move with step 6.

## Measured Today

A traced release build of `front_stage` to native on a loaded Mac, 87 s:
writing Wasm 13 s, Wasm passes and the link 11 s, Wasm to machine code 2 s.
After step 1 the same is measured for the functions it covers, and the four
programs that are slower than on Wasmtime are the test of the code's speed.

## What There Is

- `low/func.hd` is the IR with its builder and its verifier. `low/lower.hd` makes
  it from TIR, with a file each for intrinsics, strings, variants, counts and
  drops, cells and references. `low/tail.hd` makes loops of calls of the function
  itself. `low/stored.hd` is a function's bytes. None of them knows a backend.
- `low/suspend.hd` is a function that waits, `low/drive.hd` what drives one, and
  `low/frame.hd` finds what such a function keeps in its frame.
- `qbe/low.hd` writes QBE's input from it.
- `emit/direct.hd` lowers an instance for the native engine and puts the bytes in
  its unit. Nothing of it is written in Wasm, so what the lowering refuses is an
  error.
- `low/adapter.hd` writes the code of a function reference, and the function that
  gives a caller through a function value the reference to a result in memory.
  They have no body, so `direct.made` gives them a builder over their unit, and
  `low/wasm.hd` writes the Wasm backend's of the same function.

**In a unit and in a module** the function is an object file's: its bytes,
which start with a byte that is no Wasm instruction, and after them one
instruction for each thing it names (a call, a static address, a variable of the
instance's). The link patches those as it does a packed Wasm function's, and
adds no code to it. `qbe/code.hd` reads both and puts a small body of either
kind in place of its calls (`qbe/uses.hd`). A call's place in a trace is that of
its name.

**A call's ABI** is the Wasm emitter's worker: one value a leaf, a reference for
a value in memory, which the caller keeps unchanged, and the last parameter for
a result there. So either form calls the other.

**The frame** is QBE's where only the function's own accesses name its bytes, and
the program's stack, with its check, where a reference does.

## A Function That Waits

It follows LLVM's coroutine split (`CoroSplit.cpp`, `CoroFrame.cpp`). Lowering
writes the function as any other, but every wait goes to one block that leaves, and
a resumed run starts at one block that goes on, by a switch, where it waited. No
code that a resumed run passed the time before is on its way, so:

- A value or a variable that something reads past the block that resumes has a place
  in the frame. It is written where the value is given or the variable set. A block
  reads it back unless one that dominates it did, or set it, so between two waits it
  is in a register, and neither a wait nor a resumed run costs more for what lives
  over it. A number or an address that costs nothing is worked out again.
- A new run has no frame until it waits. Its places are on QBE's stack first, and
  one copy moves them into the frame that it makes then.
- The function's own bytes that something may still name past a wait cannot move, so
  they lie in the frame from the start, which a new run then makes at once. The
  others stay on the stack.
- What the frame's other makers and readers know (its arguments, providers and
  captures, and the flags of what a cancellation releases) lies where
  `low/held.hd` says, in both backends, and what only the body reads comes after
  that, at places of `low/frame.hd`'s own.

A block is written after one that reaches it (the reverse of a depth-first
postorder), because QBE's stage reads a block that only later ones reach as dead.

**The functions beside the body** make a cold frame, poll it, cancel it and release
it. `low/beside.hd` writes them once, and `low/wasm.hd` writes the Wasm backend's of
that. Each count in them is one that the body states of its function's boundary
(`tir/count.hd`), where the memory checker sees it. One that the body does not state is
refused.

**Where an instruction is from** is beside the function, one row for each of its
instructions, in a build that asks (`ORIGINS`): tools show it, and the count audit
(`link/audit.hd`) puts its hooks around the counts, loads and stores that it finds
there. The function itself is the one that programs run, as with LLVM's debug
locations, which no pass may read to decide anything.
