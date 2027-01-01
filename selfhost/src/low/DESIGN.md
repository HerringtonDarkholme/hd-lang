# Code From TIR

`pkg.low` lowers TIR to a small low-level IR, `low`, which both backends write their
code from: QBE's input for a native program, which never goes through Wasm, and Wasm
for Node and the browser.

```text
TIR -> low -> link -> QBE                              (native)
TIR -> low -> Wasm units -> link -> wasm_opt -> Wasm   (Node, browser)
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
- **The runtime's functions, and those beside a body that waits, are written
  once**, in hd or in `low`.

## Open Points

- **References in memory are 32 bits wide**, offsets from the heap's base, so that
  layouts, std and the host's boundary are the same on both backends. Whether 64-bit
  pointers are faster on native has not been measured.

`qbe/wasm.hd`, `qbe/func.hd` and `qbe/instruction.hd` compile a Wasm file as well:
`hd FILE.wasm`, a durable run, and the compiler's own stages, which stage0 writes in
Wasm.

## What There Is

- `low/func.hd` is the IR with its builder and its verifier. `low/lower.hd` makes
  it from TIR, with a file each for intrinsics, strings, variants, counts and
  drops, cells and references. `low/tail.hd` makes loops of calls of the function
  itself, and `low/thread.hd` makes `if a or b` two branches with no value between.
  `low/stored.hd` is a function's bytes. None of them knows a backend.
- `low/suspend.hd` is a function that waits, `low/drive.hd` what drives one, and
  `low/frame.hd` finds what such a function keeps in its frame.
- `qbe/low.hd` writes QBE's input from it, and `qbe/inside.hd` finds which references
  are addresses of 64 bits there: those that are `INSIDE` the heap where they are
  accessed.
- `emit/direct.hd` lowers an instance and puts it in its unit: its bytes for the
  native engine, or its Wasm. There is no other lowering, so what this one refuses is
  an error.
- `low/wasm.hd` writes Wasm from it, after `low/entries.hd` and `low/halves.hd`, with
  the nesting of `low/blocks.hd` and the jump tables of `low/table.hd`. Only what Wasm
  wants is decided there: what waits on the stack, which values have a local, what a
  `br_table` answers.
- `low/adapter.hd` writes the code of a function reference, and the function that
  gives a caller through a function value the reference to a result in memory.
  They have no body, so `direct.made` gives them a builder over their unit.

**In a unit** the function is an object file's: its bytes, which start with a byte
that is no Wasm instruction, and one instruction for each thing it names (a call, a
static address, a variable of the instance's). The link adds no code to it.

**The linked program** (`low/program.hd`) is what the link writes for the native
engine (`link/image.hd`): tables, the bytes of each function, and beside them a row
with the number of each thing that it names. `qbe/wasm.hd` makes the same of a Wasm
file, so `qbe/code.hd` reads functions of both kinds, and puts a small body of
either in place of its calls (`qbe/uses.hd`). A call's place in a trace is that of
its name.

**A call's ABI** is the same on both: one value a leaf, a reference for
a value in memory, which the caller keeps unchanged, and the last parameter for
a result there.

**The frame** is QBE's where only the function's own accesses name its bytes, and
the program's stack, with its check, where a reference does. QBE decides again
after the inlining, when a reference that a small callee took goes only to loads
and stores (`vendor/qbe/slots.c`).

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
- A new run has no frame until it waits. Its places are on the stack first, and
  one copy moves them into the frame that it makes then.
- The ways out of a cancelled run are one more switch, which a resumed run and a wait on
  a cancelled child both go to. So a point holds no code for that but a test.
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
it. `low/beside.hd` writes them once. Each count in them is one that the body states of its function's boundary
(`tir/count.hd`), where the memory checker sees it. One that the body does not state is
refused.

**Where an instruction is from** is beside the function, one row for each of its
instructions, in a build that asks (`ORIGINS`): tools show it, and the count audit
(`link/audit.hd`) puts its hooks around the counts, loads and stores that it finds
there. The function itself is the one that programs run, as with LLVM's debug
locations, which no pass may read to decide anything.
