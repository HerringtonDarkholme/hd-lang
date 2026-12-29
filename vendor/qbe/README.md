QBE 1.3 (https://c9x.me/compile/, MIT, `LICENSE`) as [pion](https://github.com/AFK-surf/pion) changed it (`vendor/qbe` there, commit `d9693a437c9bc08f7c8f6d626e9cb3ab1c27f3b4`, MIT, `LICENSE-pion`), with hd's changes on top. The first commit of this directory holds the stock source, `qbe_1.3.orig.tar.xz` with SHA-256 `d587905d620dc5e1d2bfa7c2cc642b9b837aa89a3188c6e37b53d756cf66e320`.

`README` is QBE's own. Its example C frontend, `minic/`, is not here.

From pion are the passes on SSA form (`cfg.c`, `copy.c`, `fold.c`, `gcm.c`, `gvn.c`, `ifopt.c`, `load.c`, `loop.c`, `mem.c`, `ssa.c`), `live.c`, `spill.c`, `rega.c`, `postopt.c`, the choice of x86-64 instructions (`amd64/isel.c`), and arm64.

hd's are:

- The library (`qbe.h`, `lib.c`), which several threads use at once: `obj.c`, `amd64/enc.c` and `arm64/enc.c` write machine code without an assembler, `elf.c` puts it into a file for `qbe -c`, and `words.c` reads the IL as 32-bit words. `make threads && tools/threads 4 FILE` measures it, with a file that `qbe -w` wrote. A pass takes its memory from `alloc()` and keeps its state in `THREAD` variables.
- `color.c`, which chooses registers for a whole function before `rega.c` assigns them, after [regalloc2](https://github.com/bytecodealliance/regalloc2)'s bundles, and `split.c`, which keeps a loop variable and its next value in one register, after LLVM's loop strength reduction, and moves the stores of spilled values out of paths that do not need them.
- `hd.c`, and the operations that QBE does not have: vectors, atomics, several results and traps.
- Sums and small products on x86-64 (`amd64/isel.c`): one `lea` instead of a multiplication and an addition.
- One spill slot for the values that copies between slots join (`postopt.c`), so that a loop does not copy a value from slot to slot.
- Late frames (`sinkvalues` and `lateframe` in `hd.c`): a function saves registers and makes its frame only on the paths that call. `QbeLoc` says which code has a frame, and `QbeSym` how large it is, for stack traces.
- %rbp for values (`freefp` in `hd.c`): the stack pointer stays where it is once the frame is made, so slots are at a distance from it. The arguments that a call takes on the stack have a place at the end of the frame.
- Paths without a call (`splitpaths` in `hd.c`): with weights, blocks that a function reaches with and without a call are there twice, so that a run that calls nothing saves nothing.
- Weights: `words.c` takes how often each block ran, and `fillfreq` in `split.c` guesses it for the others. The choice of registers (`fillcost`, `color.c`) and the order of the blocks (`hdlayout`, with weights `chains`) follow it, and what seldom runs of a function goes to a section of its own (`codecold` in `obj.c`). `qbe -r SEED` gives each block a random weight, for `SEED=1 tools/test.sh all`.
- Tail calls on each target (`tailcall` in `hd.c`, `Jtail`): a call that the IL marks, whose results its block returns, becomes the function's epilogue and a jump, where the arguments that go on the stack have room in the place of the function's own, as LLVM's sibling calls do. Others stay calls.
- Comparisons of one value with constants, one after the other, become a jump table (`switches` in `hd.c`).
- What `alias.c` knows of hd's heap: its globals, below the heap's address, are apart from what a word reaches above it, and one word gives one address, whoever extends it (`Osub` offsets included).
- Disjoint memory flags and loop-invariant load hoisting (`all.h`, `qbe.h`, `words.c`, `load.c`, `gcm.c`, `gvn.c`, `lib.c`): loads and stores carry Cranelift-style `MemFlags` in their lane bits (`LoadNoTrap`, `LoadInvar`, `LoadVolatile`, and disjoint `MemHeap` vs `MemMeta` alias regions). After `gvn` + `gcm_sched` (which includes same-block, call-barriered `gcm_cse` + constant folding to collapse sibling-hoisted copies), functions with loops run an iterative bottom-up natural-loop pass (`hoistloads`, after LLVM `LoopInfoBase::analyze` + LICM) that hoists invariant loads out of call-free loops into `O(1)`-linked guaranteed-entry preheaders, and only when loads hoisted runs follow-up `loadopt` + `gcm_sched`, followed by loop-aware `sink`.
- Constant hoisting (`arm64/isel.c`, `amd64/isel.c`): both targets precompute each block's outermost dominating block in one `O(V)` RPO pass (`outer[]`) and sort loop blocks with `qsort` (`O(V log V + I)`).
- Jump tables on x86-64: `jtguard` makes the bounds test a branch of its own, so a table jump keeps no register from its targets.

Left out of pion's copy, because hd has no use for it or it changed no program: its weak symbols, its reference counting stubs, the writers of Mach-O, COFF and arm64 ELF files, Windows unwinding, its own tail calls (of the text output alone), the unrolling of short counted loops, and the merging of equal ends of blocks, which would give two traps one place in the source.
