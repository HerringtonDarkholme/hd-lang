# QBE's Tests

A test is a file of functions in QBE's language with a C program that calls them. `make -j4 check-modes` runs all of them as hd uses QBE: as text, as objects and from words, without weights of blocks and with random ones; `TARGET=arm64` does it for arm64, in qemu on another machine. CI runs both on machines of their own (the job `qbe` of `.github/workflows/test.yml`).

That a function gives the right number says nothing about a rewrite that is gone. So a test may also say which instructions its object holds (`code` in `tools/test.sh`).

| Beside these tests | What it is for |
| --- | --- |
| `make check-random` | Random functions, against the same ones in C: rewrites that meet (`tools/progtest.hd`) |
| `make check-vectors` | Each operation on vectors, against C (`tools/vectest.hd`) |
| `make forms` | Each instruction that `enc.c` writes, with every kind of operand, against LLVM's assembler |
| `make check-same` | An x86-64 object, against what the assembler makes of the text |
| `crates/hd_engine/tests` | Each instruction of a Wasm file, traps, traces, tail calls and threads, on the engine |
| `selfhost/tests/qbe/ops.hd` | Each operation of hd's own IR, from hd source, against Node |

## hd's Changes And Their Tests

One row for each item of `vendor/qbe/README.md`, in its order. With the rewrite switched off, a test in the last two columns fails; "-" says why there is none.

| Change | x86-64 | arm64 |
| --- | --- | --- |
| Machine code without an assembler (`obj.c`, `enc.c`) | all as objects, `make forms`, `make check-same` | all as objects, `make forms` |
| The IL as words (`words.c`) | `make check-words` | `make check-words` |
| Several threads at once | `crates/hd_engine/tests`, which compile on several | the same |
| Registers for a whole function (`color.c`) | `arms`, `euclc`, `lea`, `loopaddr`, `thread` | `euclc` |
| A loop variable and its next value in one register (`phisplit`, `loopsplit`) | `abi1`, `loopvar` | `abi1` |
| Stores of spilled values on the paths that need them (`placestores`) | `late` | `late` |
| Vectors, atomics, several results | `vconst`, `vpress`, `vshift`, `atomic`, `results`, `make check-vectors` | the same |
| Traps | - a mark of the words alone: `crates/hd_engine/tests/traces.rs` | the same |
| Sums and small products as one `lea` | `lea` | - x86-64's alone |
| A load as an operand (`foldoperandloads`) | `memop` | - x86-64's alone |
| One spill slot for joined values (`compact_spill_slots`) | `spill1` | `dynalloc` |
| Late frames (`sinkvalues`, `lateframe`) | `late`, `deadphi` | `late`, `deadphi` |
| %rbp for values (`freefp`) | `press` | - x86-64's alone |
| Paths without a call (`splitpaths`) | `split` | `split` |
| Weights: the order of blocks (`hdlayout`, `chains`) | `cold`, `late`, `orient` | `cold`, `bitops`, `orient` |
| Weights: guessed ones (`fillfreq`) | `arms`, `heap`, `lea` | `again` |
| Weights: a section for what seldom runs (`codecold`) | `cold` | `cold` |
| Tail calls (`tailcall`) | - a mark of the words alone: `crates/hd_engine/tests/tail_calls.rs` | the same |
| Comparisons as a jump table (`switches`) | `switch`, `arms` | `switch`, `arms` |
| Arms that do the same as one block (`sametargets`) | `arms` | `arms` |
| A jump for each reason (`splitjumps`) | `splitjmp` | `splitjmp` |
| "Is a lane not 0?" (`anylane`) | `anylane` | `anylane` |
| Division by a constant multiplies (`arm64_legal`) | `divcon` (QBE's own way) | `divcon` |
| Constant multiply <=2-op cost model (`arm64_legal`, `arm64/isel.c`) | - x86-64 uses `lea` / `imul` | `mulcon` |
| Scaled-offset reassociation (`arm64_legal`) | - x86-64 folds scaled index and offset into one operand | `reassoc` |
| Shifts of vectors by a constant | `vshift` | `vshift` |
| Stubs behind the hot part (`relax`) | all | all |
| hd's heap (`apart` in `alias.c`) | `heap` | `heap` |
| Constant hoisting | `hoist` | `hoist` |
| Local CSE after GCM (`localcse`) | - an operand in memory holds the sum that it would join | `move` |
| What makes one value of two (`joins`) | `join` | `join` |
| Which way a conditional jump goes (`prefer_cond`) | `loopaddr` | `loopaddr` |
| Shifted operands, `bic`, `uxtw`, `ubfx`, `neg`, `csel` with zero | - arm64's alone | `shiftalu`, `calldead`, `sink` |
| Jump threading before SSA (`threadvars`) | `thread` | `thread` |
| Jump threading after it (`threadjmp`) | `thread2` | `thread2` |
| Ways to a join with the same values (`joinsame`) | `joinsame` | `joinsame` |
| Values that are 0 or 1 (`isw1`, `opposite`, `truth`) | `thread`, `truth` | `thread`, `truth` |
| A load marked `QBE_FREE` goes | - a mark of the words alone: `ops.hd`, whose loads have it, sees a wrong one, not one that stays | the same |
| Short copies (`movebytes`) | `move` | `move` |
| A second search for a load's content (`loadopt`) | `again`, `heap`, `slots` | `again` |
| Stores of what is there already (`storeopt`, `fieldsapart`) | `store` | `store` |
| Variables on hd's own stack (`slots.c`) | `slots` | `slots` |
| Moving addresses (`loopaddrs`) | `loopaddr` | `loopaddr` |
| Ends in place of numbers (`loopends`) | `loopend` | `loopend` |
| The place of a step (`latesteps`) | `loopend` | - its copy is no instruction in the test |
| The address of a field (`fieldaddrs`) | `heap` | `heap` |
| Tests for 0 that the flags answer (`droptests`) | `told` | |
| Equal choices (`dedupchoice`, `cmpself`) | `choice` | `choice` |
| No pair with a half just stored (`arm64_loadspair`) | | `forward` |
| The place of a loop and of its jumps (`looppad`, `jumppad`) | `loopjump` | - x86-64's alone |
| What a constant jump decides (`livephis`) | `deadphi` | `deadphi` |
| Phis that only carry one value round (`joinphis`) | `carried` | `carried` |
| The short way of a test first (`shorter`) | `ways` | `ways` |
| Compile-time speedups | - they change no code; hd's benchmarks measure them | the same |
| The bounds test of a table (`jtguard`) | `cold`, `jtbl` | - x86-64's alone |
| Aggressive dead code elimination in GCM (`earlyblk` / `schedearly`) | `adce` | `adce` |
| Loop-invariant load hoisting in GCM (`licm_hoist_loads`) | `licm`, `licm_atomic` | `licm`, `licm_atomic` |

## What Nothing Tests

Switched off, these change neither a test here nor 400 random functions, so either their case is rare or an earlier pass has it already: `sink_shifted_alu` (`arm64/isel.c`), `fuse_dead_reloads` (`postopt.c`), `narrowpars` and `usewidthle` (`copy.c`). `localcse` changes nothing on x86-64.
