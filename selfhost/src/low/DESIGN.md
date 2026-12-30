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

## Built so far (2026-12-29 19:32, scratch `lowself/selfhost`)
- `src/low/func.hd` IR, builder, verifier (Semi-NCA dominators, random-graph test); values may cross blocks.
- `src/low/lower.hd` TIR: numbers, locals, and/or, if, loop, break, continue, return, direct calls, checked + - * / %.
- `src/low/qbe.hd` writes QBE's input. `src/bin/lowtry.hd` + `../../low/runi.c` (`low/go.sh`): 9,000 calls against C, 0 wrong, arm64.
- To do: `MIN % -1` traps on x86-64 (writer must turn a divisor of -1 into 1, as qbe/arithmetic.hd does); wrapping mode; shifts, conversions, select, floats' rem/pow; SWITCH_*; then memory.
- The emit lanes (comment on #3384, 2026-12-29) make matches, counts, loans, overflow mode explicit in TIR; suspension later.

## Step 2, first half (2026-12-29 20:15)
- `low`: several results (`Result` op), `BitsOf`, `Heap`; `low/variant.hd` (cells, bits); `lower.hd`: values are lists of leaves, `walk` over places (values, variables, memory), NEW_STRUCT/TUPLE/VARIANT, wraps_some, SWITCH_TAG/INT by halves, load/store by `outermost`.
- `src/bin/shapes.hd` + `low/run2.c` (`low/go2.sh`): 641 random types, make/read/store/call, 0 wrong on arm64; 59 left out.
- Left out: values in memory (more than 16 leaves), results past 15. Then: lists, strings, bounds checks, `Is`, globals, `Ref` of a local, counts.

## Step 2, second half (2026-12-29 20:36)
- Values in memory (more than 16 leaves) are one address of bytes that never change; block copies; frame slots; references to locals; results past 15 through the caller's memory. `shapes`: 700 random types, 0 wrong on arm64. x86-64 not tried.
- **The machine stack lies inside the heap's 4 GiB window**, so a 32-bit reference can name a frame slot, and QBE still moves slots to registers.
- **Static data lies at the start of that window, the code just before it**, so a binding is a symbol the linker resolves and a reference to it is `address - heap`.
- `low/intrinsic.hd`: std's intrinsics on numbers and memory, builtin operations; what is left is a call of the runtime by name.
- A survey (`survey.py` patches `emit/emitter.hd` so that every function is also lowered here, and reports why one is refused; needs a scratch tree and `HD_JOBS=1`): `bxt/four.hd` 59 of 144 functions lower whole. Next by count: ends of loans, empties, releases, drops, retains (all wait for the counts lane), `Box`, `panic`, matches (matches lane), calls of values.

## Both processors (2026-12-29 20:56)
- `low/go3.sh` (intrinsics and builtin operations): 136 functions, 48,496 checks, 0 wrong on arm64.
- `low/x86.sh` runs the inputs of go2.sh and go3.sh on x86-64 under Rosetta (`tox86.py` rewrites the harnesses): shapes 700 programs and intrinsics 48,496 checks, 0 wrong. The heap's register is x28 on arm64, r15 on x86-64.
- Providers and closure conversion were given out as lanes 8 and 9 (comment 8206612354): do not lower CallValue, CLOSURE, contexts here before they land.

## Strings and dead calls (2026-12-29 21:40)
- `Program.text` gives the symbol of a string's bytes; a constant is a reference to them and a length. A call the link calls dead stops the program. Both have tests in `low/lower.hd` (`hd test src/low/lower.hd`).
- `panic` and `threads_reachable` were gaps of the survey's stand-in, not of the lowering: they are runtime calls.

## How to run the harnesses

A start, not finished work: tidy or drop what does not serve. For each of
`lowtry` (`runi.c`), `shapes` (`run2.c`) and `lowkey` (`runk.c`):

    hd build --engine node --format wasm src/bin/NAME.hd
    node tests/low/runall.mjs build/debug/files/NAME.wasm > cases.txt
    cc -w -O1 -DFILL_AT=72 -Ivendor/qbe -o run tests/low/HARNESS.c QBE_OBJECTS
    ./run < cases.txt

`QBE_OBJECTS` are vendor/qbe's, without main.o. `tox86.py IN.c OUT.c`
rewrites a harness for x86-64. The harnesses name `arm64_apple` as target.

## Not covered

Counts and drops, closures and trait values, providers, host calls,
suspension, threads, `Box`, `DefaultCall`, float remainder and power,
min, max and saturating arithmetic, and the matches that TIR states since
batch 79. In batch 80 the overflow mode is a part of the `PRIM` word:
`lower.hd` still reads the older form.
