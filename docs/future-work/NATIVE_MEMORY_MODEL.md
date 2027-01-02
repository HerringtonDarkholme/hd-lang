# Native 64-Bit OS Memory Model

Status: accepted direction, 2027-01-01; domain: compiler internals, runtime and host, CLI; owner approved moving native off Wasm linear memory onto direct 64-bit OS pointers, defaulting native `usize` to 64 bits, and moving REPL sessions and durable runs onto OS memory.

## The Proposal

Native `hd` programs stop running inside a Wasm linear-memory arena. Pointers on native are real 64-bit OS virtual addresses (`usize` = 64 bits), memory comes from OS `mmap`/`VirtualAlloc2` 2 MiB aligned segments indexed by a lock-free 3-level 4 KiB radix directory, and Wasm linear memory (`--target wasm32|wasm64`) stays strictly for Wasm output and `hd FILE.wasm`.

```text
Before (native on Wasm linear memory):
  hd run app.hd  -> usize=32-bit, Map::reserve(BELOW 2 GiB + 8 GiB heap),
                    pinned heap reg + (heap + extuw(ref)) on every access,
                    4 GiB cap, shadow stack in heap, hd.x copy on host calls,
                    SharedMemory memfd for threads, 4 KiB page diffs for REPL.

After (native on 64-bit OS pointers):
  hd run app.hd  -> usize=64-bit, direct 64-bit OS pointers, no heap arena,
                    2 MiB aligned OS segments + 12 KiB 3-level radix dir (256 TiB),
                    native QBE stack slots, compact VmCtx (few KiB),
                    zero-copy (ptr, len) host calls, process-shared threads,
                    journal-replay REPL & durable runs.
  hd build --target wasm32|wasm64 -> explicit Wasm linear-memory output.
```

## Open Questions

1. Should debug `hd build` (without `--release`) on `native` write a native artifact (`build/debug/NAME`) or keep writing `build/debug/NAME.wasm`? Recommended: write a native executable/image by default and require `--target wasm32|wasm64` (or `--format wasm`) for `.wasm`.
2. Does the switch wait for a bound on a REPL's replay after Ctrl-C? [Answer 2](#2-what-bounds-a-replay) gives what it costs: all that the kept inputs computed, and a record that no longer ends at `SESSION_CAP` (64 MiB), where a Wasm session writes a checkpoint (`cli.repl.checkpoint.continue`). Recommended: switch with replay, and add the image that bounds it after.

## Problems It Solves

1. **4 GiB toy heap cap.** `let buf = List::with_capacity(5_000_000_000)` panics today on native because native defaults to `wasm32` (`usize` = 32-bit, `room_bytes()` = `0xFFFE_0000`, threaded `wasm64` capped at 16 GiB). With 64-bit OS pointers, programs use full OS virtual memory (up to 256 TiB on 48-bit VA).
2. **Startup, memory, and codegen overhead.** Every native start maps 10 GiB (or 262 GiB on `wasm64`) of guard/arena VA, pins a heap base register, emits `heap + extuw(ref)` or `index >> 38` bounds checks, runs a shadow stack in linear memory, copies host arguments through 64 KiB `hd.x`, and allocates `memfd`/temp files for threads. Direct OS pointers remove all of it.
3. **Self-hosting Rust blocker.** Today ~25K–35K lines of Rust (`hd_driver`, `hd_stages`, `hd_stages_native`, `hd_native`, `hd_host` stage RPC) exist because compiler stages are isolated linear-memory instances copying serialized bytes across `hd.x`. Direct 64-bit OS pointers let `hd` link its stages into one native binary.

## How It Works

### 1. Target Model
- `Target::Native` (default on the `native` engine): 64-bit `usize`, direct OS pointers, no linear memory.
- `Target::Wasm32` / `Target::Wasm64`: explicit Wasm linear-memory targets (`--target wasm32|wasm64`, `[build] target`).
- Toolchain cache keys (`crates/hd_driver/src/toolchains.rs`) include the target name (`"native"`, `"wasm32"`, `"wasm64"`), so native and Wasm cache entries never collide.

### 2. Aligned-Segment OS Allocator & Lock-Free Radix Directory (`lib/std/rt/`)
- Four minimal OS primitives in `std.rt.sys` (Linux, macOS, Windows), which calls the system's C functions. The engine only holds a list of what a program has mapped: `std` says each change to it by one call (`hd_segment`), and the end of the program or the session gives back what is left.
  - `os_alloc(bytes, align) -> usize`: zeroed RW pages (`mmap` + slack trim on Unix; `VirtualAlloc2` with `AddressRequirements.Alignment` on Windows).
  - `os_free(ptr, bytes)`: `munmap` on Unix; `VirtualFree(ptr, 0, MEM_RELEASE)` on Windows.
  - `os_wait_u32(addr, expected, timeout_ns)` / `os_notify(addr, count)`: direct futex / striped condvar / `WaitOnAddress` on any aligned 64-bit address.
- **2 MiB aligned segments** (`SEG_SIZE = 1 << 21`): small/medium objects (`<= 32 KiB`, 39 size classes: by 8 bytes up to 128, where the linear heap has 32 by 16, and the same above) live inside 2 MiB segments with a 32-entry 64-KiB page descriptor table at segment offset 0. Large runs (`> 32 KiB`) use multi-page runs inside segments or direct `os_alloc` for huge blocks (`>= 1.5 MiB`).
- **3-level 4 KiB lock-free radix directory (`9 + 9 + 9 = 27` bits over `ptr >> 21`, 48-bit VA = 256 TiB)**:
  - Each level is 512 × 8B = 4 KiB (12 KiB total for small programs). Leaves are allocated lazily under a mutex and read lock-free with atomic loads.
  - Entry `0` = not heap (static `.rodata`, OS stack, foreign/arbitrary integer) -> `block_of` / `owner_of` / `checked_report::block_at` return `0` in O(1) without ever faulting. This replaces `address < HeapFloor`, `page_number >= known`, `owner_entry`, and `pages()`.
  - Entry `seg | TAG_SEGMENT` -> inspect segment header; `run_base | TAG_LARGE` -> return `run_base`.
  - `checked::first_live()` iterates registered segments in the radix tree instead of scanning `16..pages()*65536`.

### 3. Native 64-bit `low` -> QBE -> `hd_engine`
- In `selfhost/src/low/`: on `Target::Native`, `Ty.Ptr` is first-class across params, results, vars, `Op.Named`, `Load`, `Store`, and `Call`. `Op.Heap`, `Op.RefOf`, `Op.Exchange`, `Op.Pages`, `Op.Grow`, `Op.Data` are Wasm-only.
- `Op.Slot` lowers to QBE's native stack (`alloc8`/`alloc16`), removing the shadow stack (`Global.Stack`, `Body.open`/`close`, `Oframe`/`Oslot`). Hardware fiber-stack guard pages catch stack overflow.
- `qbe/inside.hd` and `Oheap` base arithmetic are skipped on native. Static `EMPTY_STRING` is a zero-header `.rodata` symbol, never integer `16`. Static records and vtable parent pointers emit full 8-byte pointers. `rt:release_drain` links the blocks that wait through their own dead headers, for each address below 2^48, instead of `u32(block >> 3)` ([answer 3](#3-a-drop-takes-no-memory)).
- **Compact `VmCtx`**: `r15`/`x28` points to a small per-thread `VmCtx` (few KiB, no `BELOW = 2 GiB`, no `Heap` mmap, no `SharedMemory` `memfd`) holding `STORE` (`ACTIVATION`, `HOST_CALL`, `EPOCH`, `DEADLINE`, `RAN`, `COPY`, `FILL`, `RESULTS`, `REPLY_PTR`, `REPLY_LEN`, `RODATA_BASE`) and instance globals/tables.
- **Traps without `BELOW`**: ARM64 already uses `udf #(0x100 + code)`. x86-64 emits 2-byte `ud2` and looks up faulting `rip` in a sorted `(pc_offset, trap_code)` table in `Code` (O(log n) only on cold trap).
- **`.rodata` + load-time 64-bit fixups**: Static data that the program never writes lies in the image right before the code, in the same mapping. Its pointers are patched once, before the mapping becomes executable, and the code names it relative to itself (`lea` from `rip`, `adrp` and `add`), so an address takes no read of memory. Prior art: the small code model of the ELF and Mach-O ABIs. Data that it does write (the slots of values that are computed at the start, and what points to those) has a mapping of each instance's own, which the code reads at `RODATA_BASE` of `VmCtx`.
- **Static data is below 64 GiB, and the heap is not**: `std.rt.sys` takes no memory for objects below `HEAP_START`, 2^36, and the engine asks the system for a place below it for each image and each instance's static data. So a count skips a static object by one comparison with a constant, which takes no start address and no register. An image that the system places elsewhere is right too: its counts take the slow path. Prior art: the address range in .NET's write barrier (`g_lowest_address`), and mimalloc's hints from 2 TiB on.

### 4. Host ABI, REPL Sessions & Durable Runs
- **Zero-copy host boundary**: Guest -> Host passes native `(ptr, len)` directly; Host -> Guest writes into a reusable `host.reply_buf: Vec<u8>` exposed via `REPLY_PTR`/`REPLY_LEN` (removing `hd.x` memory 1 and `c_heap` offset math). C providers (`crates/hd_host/src/host/package.rs`) and `Borrowed` spans receive real 64-bit pointers directly.
- **Threads**: Share the process VA space with one fresh `VmCtx` + fiber stack per thread; `watch` calls `os_wait_u32`/`os_notify` directly.
- **Durable runs**: Already 100% pure host-call journal replay; pin `program.native` instead of `program.wasm` and bump `RUNTIME_ABI_REVISION`.
- **REPL sessions**: each input's module has `.rodata` of its own, as a program does, so nothing takes its place from the heap and the host patches no address (`SessionInfo` v2 says only that). All modules of a session share the first one's `VmCtx`, where each has a part of its own, so a call from one input to another's function, also through the table, costs what one in a module does. Ctrl-C rolls back by a replay of the journal, with no `MemoryImage` and no `Store` compaction. Prior art: a linker namespace of LLVM's ORC (`JITDylib`), whose later modules name symbols of the earlier ones in one context.

## Cost

| Component | Change / Cost |
| --- | --- |
| Per-access runtime cost | Drops `heap + extuw(ref)` / `index >> 38` check; `block_of` is O(1), 3 atomic loads, but not cold: each free makes them too ([answer 4](#4-a-block-lookup-is-not-cold-yet)) |
| Allocator memory overhead | 12 KiB committed for 3-level radix dir on small programs; 0 upfront multi-GiB VA reservation; O(live segments) |
| Trap lookup (x86-64) | O(log T) binary search on cold trap only; 0 overhead on non-trapping path; saves 2 GiB VA guard |
| Load-time `.rodata` fixups | O(F) single linear pass over static pointer relocations once at instantiation |
| Startup & RSS | Eliminates 10 GiB/262 GiB `mmap`, `BELOW` guard, `hd.x` page commit, and `SharedMemory` temp files |
| Rust / hd code | Adds ~900 lines in `hd_engine`/`std.rt`; deletes `qbe/inside.hd` (420), `SharedMemory` on native, `hd.x` copy paths, `MemoryImage` checkpoints, and unlocks retiring ~25K–35K lines of multi-stage Rust |
| Wasm size & web compiler | Unchanged (`--target wasm32|wasm64` keeps existing Wasm backend intact; web gzip stays within 2 MB cap) |

| Pointer size | A pointer is 8 bytes, not 4: the largest cost, to be measured ([answer 1](#1-what-8-byte-pointers-cost)) |
| Drop | No memory and no shared word; on Linux x86-64, 13 to 21% less time than the chunk stack that it replaces ([answer 3](#3-a-drop-takes-no-memory)) |
| REPL Ctrl-C | The guest's computing of every kept input, once more ([answer 2](#2-what-bounds-a-replay)) |

## Answers To The Review

The five points of the orchestrator's review (#3384, comment 8273470765).

### 1. What 8-Byte Pointers Cost

**Over the 103 programs of `bench/programs`, time stays the same and peak memory
falls by 4%** (geometric means: 0.996 and 0.959). Medians of 7 alternating
release runs on Linux x86-64 against `2a32057ec8`, which kept a native program in
32-bit linear memory. `hello` takes 3.8 ms on both and 18.8 MiB for 19.8 MiB.
These programs take over 3% more time or memory:

| Program | Time, 4-byte | Time, 8-byte | Change | Peak memory, 4-byte | Peak memory, 8-byte |
| --- | ---: | ---: | ---: | ---: | ---: |
| `list-mut-string` | 12.0 ms | 17.5 ms | +46.5% | 19.1 MiB | 18.3 MiB |
| `list-pop-string` | 13.9 ms | 19.2 ms | +38.1% | 45.1 MiB | 51.1 MiB |
| `list-push-string` | 13.4 ms | 18.0 ms | +33.9% | 45.3 MiB | 51.0 MiB |
| `list-sort-string` | 21.4 ms | 27.2 ms | +27.2% | 19.1 MiB | 18.3 MiB |
| `expr-eval` | 119.8 ms | 145.1 ms | +21.1% | 19.1 MiB | 18.2 MiB |
| `map-keys-i32` | 14.3 ms | 17.1 ms | +19.8% | 19.1 MiB | 18.3 MiB |
| `list-filter-string` | 17.9 ms | 21.4 ms | +19.6% | 19.1 MiB | 18.3 MiB |
| `awfy-havlak` | 59.8 ms | 70.0 ms | +17.0% | 19.2 MiB | 22.8 MiB |
| `binary-trees` | 233.7 ms | 272.7 ms | +16.7% | 22.0 MiB | 30.0 MiB |
| `map-get-short-keys` | 78.6 ms | 91.0 ms | +15.7% | 19.1 MiB | 18.4 MiB |
| `string-slice-compare` | 25.3 ms | 29.0 ms | +14.4% | 19.1 MiB | 18.4 MiB |
| `string-split` | 28.7 ms | 32.6 ms | +13.8% | 19.2 MiB | 18.4 MiB |
| `map-get-key-i32` | 22.7 ms | 25.3 ms | +11.8% | 19.1 MiB | 18.3 MiB |
| `list-get-string` | 9.7 ms | 10.7 ms | +10.6% | 19.1 MiB | 18.3 MiB |
| `string-format-int` | 32.1 ms | 35.4 ms | +10.5% | 19.1 MiB | 18.4 MiB |
| `list-filter-i32` | 10.1 ms | 11.2 ms | +10.4% | 19.1 MiB | 18.3 MiB |
| `map-keys-string` | 19.3 ms | 21.3 ms | +10.4% | 19.1 MiB | 18.3 MiB |
| `map-get-varied-keys-i32` | 64.9 ms | 71.2 ms | +9.7% | 19.1 MiB | 18.3 MiB |
| `resources` | 41.7 ms | 45.6 ms | +9.3% | 19.1 MiB | 18.3 MiB |
| `task-pipeline` | 40.8 ms | 44.1 ms | +8.0% | 19.1 MiB | 18.3 MiB |
| `json` | 101.7 ms | 109.4 ms | +7.6% | 68.6 MiB | 69.2 MiB |
| `readonly-comparison` | 29.6 ms | 31.5 ms | +6.5% | 19.1 MiB | 18.3 MiB |
| `string-concat-literal` | 204.0 ms | 214.0 ms | +4.9% | 19.1 MiB | 18.3 MiB |
| `list-for-value-i32` | 9.2 ms | 9.6 ms | +4.6% | 19.1 MiB | 18.3 MiB |
| `list-contains-string` | 54.5 ms | 56.8 ms | +4.2% | 19.2 MiB | 18.4 MiB |
| `list-for-borrow-i32` | 9.1 ms | 9.4 ms | +4.0% | 19.1 MiB | 18.3 MiB |
| `list-for-value-string` | 5.9 ms | 6.1 ms | +3.8% | 19.1 MiB | 18.3 MiB |
| `shared-loans` | 23.9 ms | 24.8 ms | +3.8% | 19.1 MiB | 18.4 MiB |
| `langarena-life` | 136.3 ms | 141.4 ms | +3.8% | 19.1 MiB | 18.4 MiB |
| `list-for-borrow-string` | 5.9 ms | 6.1 ms | +3.7% | 19.2 MiB | 18.3 MiB |
| `list-sort-i32` | 9.7 ms | 10.1 ms | +3.7% | 19.1 MiB | 18.2 MiB |
| `empty` | 3.8 ms | 3.9 ms | +3.5% | 19.1 MiB | 18.2 MiB |
| `merkletrees` | 85.6 ms | 87.1 ms | +1.7% | 19.4 MiB | 21.0 MiB |
| `sieve` | 143.9 ms | 144.4 ms | +0.4% | 48.1 MiB | 49.9 MiB |
| `list-stdlib-sort` | 43.0 ms | 29.0 ms | -32.5% | 22.1 MiB | 22.8 MiB |

Most of them move, sort or chase what doubled: a string is 16 bytes in a list for
8, and a tree's node has two references of 8. The same lane built for
`--target wasm32` runs them about as fast as the base does, so this is the width
itself.

What grows is each reference in a payload. What does not:

- the 8-byte header, and numbers and bytes in a list, a map or a string;
- an object whose references fit in the room that its size class leaves. Each
  block is a multiple of 8 bytes here and of 16 with 4-byte pointers, so a box
  of two references, 16 bytes there, takes 24, and a box of one takes 16 with
  both. A node of `binary-trees` is such a box of two: 8 bytes of header and 16
  of references, and no rounding.

No program lands slower without the owner's yes.

### 2. What Bounds A Replay

**Nothing in the session bounds it today but the work of its inputs.** The
first input after a Ctrl-C starts a new store and runs every kept input again
(`rollback_native_linked` in `crates/hd_host/src/session.rs`).

| Part of a kept input | In a replay |
| --- | --- |
| A call of the host: `sleep!`, a process, a file, a request | Returns its recorded result at once. Nothing waits, and nothing happens twice |
| The guest's own computing | Runs again, in full |
| An input that was stopped or cancelled | Left out |

Measured on Linux x86-64: a session had run `sleep!(s(2))` and a loop of 5.7 s.
After a Ctrl-C the next input took 5.7 s, and the one after it 0.04 s. So a build
or a long sleep costs a replay nothing, and a long computation costs all of it.

Three limits that follow, none of them fixed yet:

- **The record has no cap on native.** `SESSION_CAP` (64 MiB) makes a Wasm
  session write a checkpoint. A native one writes none, and keeps each result
  that the host gave for as long as it lives.
- **A replay can't be stopped.** It takes the interrupt away while it runs, so a
  second Ctrl-C waits for its end.
- **Each Ctrl-C pays again.** N of them in a session of W seconds of computing
  cost up to N × W.

**Why not page differences on OS memory?** They would work: a segment stays at its
address while the session lives, so its old pages can be copied back in place.
They need the changed pages of each input, which is a write-protect fault for
each first write, on three operating systems, with a copy of the runtime's
globals and of the allocator's own state. Replay needs none of this, and a
session that computes little pays little.

**Recommended:** keep replay, and save an image only when it pays. When the kept
inputs since the last image have computed for longer than a copy of the live
segments takes, copy them at the end of an input. A Ctrl-C then costs at most
about two copies of the live heap, however long the session is. Until that
exists, a replay should print that it runs, and a second Ctrl-C should end it and
start an empty session. This is not built, and it is the owner's choice whether
the switch waits for it.

### 3. A Drop Takes No Memory

The review is right: a dead object's own words hold the link, and there is no
second structure. This is built in `selfhost/src/emit/rt/object.hd`.

```text
 block + 0   count        bit 0         1: the next block is in the same 16 GiB
                          bits 1 to 31  bits 3 to 33 of the next block's address
 block + 4   descriptor   kept whole, but when the next block is further off:
                          bits 0 to 15  release glue, kept
                          bits 16 to 29 bits 34 to 47 of that address
                          bit 30        in the collector's buffer, kept
```

- **It fits.** A block starts on 8 bytes, and std's page directory refuses an
  address of 2^48 or above, so 45 bits are the whole address. This holds for a
  block in a segment, for a huge block and for another thread's block alike.
- **Nearly always one store.** Two blocks that wait after each other nearly always
  lie in one 16 GiB, which one shift and one branch tell. Then the count word holds
  the whole link, and the descriptor keeps the size class, by which the code frees
  the block without a call.
- **The bits are free.** Bits 16 to 21 count loans, and a loan holds a count, so
  the last count leaves none. Bits 22 to 24 are the cycle collector's, which does
  not see a dying block. Bits 25 to 29 are the size class, which std's `free` finds
  in the segment's header when a far link lies over it. The kind that a checked
  build reports is part of bits 0 to 15.
- **No race.** Only the thread that took the last count writes the block's
  header, and the list's head is that thread's own. Two threads that drop
  objects of one segment share no word until `free` gives a foreign block back
  to its owner, as it did before.
- **A full heap.** A test drops a million boxes of boxes, and a chain of a
  million, while the operating system refuses every request: no page, no
  segment and no block. The chunk stack before this ended with
  `heap-exhausted`.
- **A collection inside a drop.** The tests found a fault that was there on every
  target. A `Drop` hook that allocates can start a cycle collection in the middle
  of a drain. Its trace then released counts for real, and it walked blocks that
  were already dead: wasm32 read out of bounds. A dying candidate now leaves cycle
  collection first, as CPython untracks an object before its dealloc, and the
  collection sets the drain aside until it ends.

| Drop, Linux x86-64, median of 9 runs | Chunk stack | Link in the header | |
| --- | ---: | ---: | ---: |
| A list of 1,000,000 boxes of boxes, native | 18.6 ms | 16.2 ms | -13% |
| A chain of 1,000,000 boxes, native | 18.3 ms | 15.7 ms | -14% |
| A tree of 1,048,575 nodes, native | 16.4 ms | 12.9 ms | -21% |
| A tree of 524,287 `*mut` nodes that could be in a cycle, native | 13.1 ms | 10.8 ms | -18% |
| The same four with `--target wasm64` | | | -20 to -26% |

The list's peak memory falls from 53 to 44 MB, and the others stay level. On
`wasm32`, whose link was in the count word before too, the four drops are level:
-8% to +2% over 41 runs, each less than the spread of its runs. Only the fix for
a collection inside a drop changes that target: a load, a test and a branch for
each block that waits.

### 4. A Block Lookup Is Not Cold Yet

**Programs that build text or count views make millions of lookups, and a free or
the cycle collector next to none.** Calls over a whole run of some bench programs,
counted in `std.rt.os_alloc`:

| Program | `str_append`, tails and `release` under the collector (`owner_of`) | `retain` and `release` inside a block | The collector's walk and new frames (`block_of`) | Read from the root | Frees of a large block |
| --- | ---: | ---: | ---: | ---: | ---: |
| `string-add-build` | 66,015 | 17 | 0 | 2 | 5 |
| `string-concat-literal` | 0 | 5,000,000 | 0 | 1 | 0 |
| `log-stats` | 0 | 9,000,139 | 0 | 34 | 9 |
| `map-get-short-keys` | 0 | 10,003,000 | 0 | 1,001 | 1 |
| `json` | 1,530,024 | 1,020,003 | 0 | 3 | 21 |
| `regex-scan` | 246,789 | 246,652 | 0 | 8 | 16 |
| `awfy-havlak` | 4 | 0 | 55,414 | 3 | 616 |
| `task-pipeline` | 506,244 | 675,001 | 168,751 | 168,756 | 0 |
| `binary-trees` | 1 | 0 | 0 | 1 | 0 |

`task-pipeline` reads from the root once a message, for an address in a region
that holds no heap, such as null: the cache keeps no leaf for one.

A free needs no lookup: the address that it gets is always a block's, so its low
21 bits say where its segment or its huge mapping starts, as in mimalloc, and
whether it is a huge one, whose block follows the header directly. Only an address
that may be static or a view needs the directory: `owner_of` in `str_append`, in a
string's tail and in `retain` and `release` of an address inside a block. Each heap
keeps the last 16 leaves that it read, as jemalloc's `rtree_ctx` does, so such a
lookup is one load of the directory while it stays in 16 GiB.

### 5. What Holds A Wrong Address

A fault of the compiler or of `std.rt` can now reach the host's memory. A package
written in hd can't cause one: bounds and arithmetic are checked as before.

| A wrong address | Checked build | Release build |
| --- | --- | --- |
| A count on a freed object, or a second free | Panics `count-audit`: the block holds `POISON` | May corrupt memory |
| A write to a freed block | Panics when the block leaves the quarantine, or at exit | May corrupt memory |
| A read of a freed block | Gives `0xdededede…` while the quarantine holds it, which as an address is above 2^48 and traps | Gives old or new data |
| A count on an address inside a block that should be its start | Panics `count-audit` | May corrupt memory |
| A free of what is no block's start | Panics `count-audit` | Ignored outside the heap; may corrupt memory inside it |
| An object never freed, or freed twice by count | Panics at exit | Not seen |
| A null or unmapped address | Traps | Traps |
| A write to static data | Traps: the pages are read-only | Traps |
| A write past a stack | Traps on the guard page | Traps |
| A write to another **live** block, or to the host's own memory | **Not caught** | **Not caught** |

The last row is what changes. On linear memory such a write stayed in the
program's own memory, or trapped. Two things narrow it:

- **The same program on Wasm.** The suite also runs on `wasm32` and `wasm64`,
  from the same `low` and, but for the allocator, the same `std.rt`. A wrong
  address there can only reach the program's own memory, or trap. Keep
  these runs in the gate of each change to `low`, `own`, `layout` or `std.rt`.
- **Not built:** a checked build could ask the page directory about each raw load
  and store of `std.rt`, and refuse one that is in no block, no static data and no
  stack. That catches the host's memory, not another live block.

While a dropped object waits in a drain, its count word holds the link, on each
target. So a checked build does not see a stray count on it in that time. It sees
it after the free.

---

## Appendix A. Stress Test

1. **ASLR pointers in `block_of` / `checked_report::block_at` (static `.rodata`, OS stack, arbitrary integers).**
   - *Adversarial case:* `str_append` calls `owner_of` on a string literal in `.rodata`; `checked_report` passes arbitrary integers (e.g., `0xDEAD_BEEF_0000` or `16`) to `block_at`. Under ASLR, `.rodata` or the OS stack can sit numerically *above* or *below* `mmap` segments, breaking `address < heap`.
   - *What happens & fix:* `block_of` first checks `ptr < (1 << 48)` (or `57` on LA57) and walks the 3-level radix tree (`root[l1] -> l2 -> l3`). Unmapped, static, stack, and garbage integers hit a `0` entry at L1, L2, or L3 and return `0` without ever dereferencing `ptr`.
2. **Deep RC drop chain past 16 GiB (`rt:release_drain`).**
   - *Adversarial case:* Dropping a linked list of 1,000,000 nodes allocated at `0x0000_6000_0000_0000` (standard macOS/Linux mmap range).
   - *What happens & fix:* Today `packed(block)` does `u32(block >> 3)`, truncating the upper 29 bits and corrupting memory on the first drain. The dead header holds the whole link instead: `address >> 3` is 45 bits, the count word takes 31 of them and, for a block in another 16 GiB, the descriptor the other 14. So a drop is O(1) for each object, with no recursion and no memory, and `HEADER` stays 8 bytes.
3. **macOS Apple Silicon `MAP_JIT` distance to `.rodata`.**
   - *Adversarial case:* On macOS arm64, `code.image` is mapped with `MAP_JIT` while writable-then-RO `.rodata` is a normal `MAP_ANON` mapping. The kernel routinely places them > 4 GiB apart, so `ADRP` from `code.image` to `.rodata` fails with `"arm64 adrp target out of 4 GiB range"`.
   - *What happens & fix:* The two are one `MAP_JIT` mapping. The constant static data ends where the code starts, and its pointers are patched in the same `pthread_jit_write_protect_np` window in which the code is written, so `ADRP` always reaches it. Only static data that the program writes has a mapping of its own, and the code reaches that one at `RODATA_BASE` in `VmCtx`, never by `ADRP`. Pure-byte QBE float constants with no pointers stay in `code.image` as today.
4. **Windows `VirtualAlloc2` alignment and `VirtualFree` release.**
   - *Adversarial case:* Unix over-allocates `bytes + align - page` and `munmap`s leading/trailing slack, which fails on Windows (`VirtualFree(MEM_RELEASE)` cannot free partial regions).
   - *What happens & fix:* Windows uses `VirtualAlloc2` with `MemExtendedParameterAddressRequirements` (`Alignment = 2 MiB`), returning an exact aligned base pointer with zero slack so `VirtualFree(ptr, 0, MEM_RELEASE)` always succeeds. (`VirtualAlloc2` is already imported in `crates/hd_engine/src/os/windows.rs`.)
5. **5 GiB single `List[u8]` allocation and > 4 GiB multi-threaded heap.**
   - *Adversarial case:* Allocating a 5 GiB `List[u8]` and touching the first and last bytes, plus spawning 8 threads allocating across > 4 GiB and synchronizing via `atomic_wait_u32` on a heap-allocated `AtomicU32`.
   - *What happens & fix:* `std.rt.memory.room_bytes()` returns `0xFFFF_FFFF_FFFE_0000` on 64-bit, `rt:list_buf` uses 64-bit capacities, large blocks allocate directly via `os_alloc` (registering every covered 2 MiB chunk in the radix tree), and `os_wait_u32`/`os_notify` operate directly on the 64-bit address without any 16 GiB `SharedMemory` cap.
6. **REPL Ctrl-C mid-mutation and incremental epoch relocations.**
   - *Adversarial case:* Epoch 0 binds `let mut xs = [1, 2, 3]`, epoch 1 defines a closure capturing a string literal, epoch 2 mutates `xs` and hangs in an infinite loop until Ctrl-C.
   - *What happens & fix:* Epoch 1's static string is in the `.rodata` of epoch 1's own module, next to that module's code, and the closure's code is in the session's one table. On Ctrl-C, the session drops its OS segments and replays epochs 0–1 from the journal (same path as `:reload`), restoring exact state without 4 KiB linear-memory page diffs.

---

## Appendix B. Prior Art, With Code

### 1. jemalloc `rtree` (Multi-Level Lock-Free Radix Tree for `ptr -> extent`)
```c
// jemalloc/include/jemalloc/internal/rtree.h (simplified)
static inline rtree_contents_t rtree_read(tsdn_t *tsdn, rtree_t *rtree, uintptr_t key) {
    uintptr_t subkey = rtree_subkey(key, 0);
    rtree_node_elm_t *node = atomic_load_p(&rtree->root[subkey], ATOMIC_RELAXED);
    if (unlikely(node == NULL)) return (rtree_contents_t){0};
    rtree_leaf_elm_t *leaf = atomic_load_p(&node[rtree_subkey(key, 1)].child, ATOMIC_RELAXED);
    if (unlikely(leaf == NULL)) return (rtree_contents_t){0};
    return rtree_leaf_elm_read(tsdn, rtree, &leaf[rtree_subkey(key, 2)]);
}
```
Design choice: maps any 48/57-bit virtual address to its allocation metadata in O(1) lock-free loads, returning null for non-heap addresses. **Taken by hd:** 3-level 4 KiB radix tree over 2 MiB chunks for `block_of` / `owner_of` / `checked_report`. Source: https://github.com/jemalloc/jemalloc/blob/dev/include/jemalloc/internal/rtree.h

### 2. Go `runtime/mheap.go` (`mheap.arenas` Sparse 64-bit Arena Map)
```go
// Go src/runtime/malloc.go & mheap.go (simplified)
const heapArenaBytes = 1 << 26 // 64 MiB on 64-bit Linux
func arenaIndex(p uintptr) arenaIdx { return arenaIdx((p + arenaBaseOffset) / heapArenaBytes) }
func (h *mheap) arenaOf(p uintptr) *heapArena {
    ai := arenaIndex(p)
    l2 := h.arenas[ai.l1()]
    if l2 == nil { return nil }
    return l2[ai.l2()]
}
```
Design choice: replaces Go's old contiguous 512 GiB reservation with a sparse arena directory so Go scales to arbitrary OS `mmap` layouts (ASLR, huge RAM, Windows). **Taken by hd:** sparse directory instead of contiguous arena; **changed:** 2 MiB chunks + 4 KiB levels instead of 64 MiB arenas to keep tiny-program RSS under 2 MiB. Source: https://go.dev/src/runtime/mheap.go

### 3. mimalloc Aligned Segments (`_mi_ptr_segment`)
```c
// mimalloc/include/mimalloc/internal.h (simplified)
#define MI_SEGMENT_SIZE (1ULL << 22) // 4 MiB aligned
static inline mi_segment_t* _mi_ptr_segment(const void* p) {
    return (mi_segment_t*)((uintptr_t)p & ~(MI_SEGMENT_SIZE - 1));
}
```
Design choice: aligns every segment to its size so metadata sits at offset 0 of the segment (`ptr & ~MASK`). **Taken by hd:** 2 MiB aligned segments with the 32-page descriptor header at offset 0, guarded by the radix tree so static/stack pointers never fault. Source: https://github.com/microsoft/mimalloc/blob/main/include/mimalloc/internal.h

### 4. Wasmtime / Cranelift `TrapTable` (`ud2` + Sorted PC Binary Search)
```rust
// wasmtime/crates/environ/src/trap_encoding.rs (simplified)
pub fn lookup_trap_code(text_offset: u32, offsets: &[u32], traps: &[Trap]) -> Option<Trap> {
    let idx = offsets.binary_search(&text_offset).ok()?;
    Some(traps[idx])
}
```
Design choice: emits a 2-byte `ud2` on x86-64 and decodes the trap code from the faulting PC in a sorted side table, zeroing hot-path cost and needing no guard-page address space. **Taken by hd:** sorted `(pc_offset, trap_code)` table in `hd_engine::Code` on x86-64 (paired with existing `udf #imm` on arm64), eliminating `BELOW = 2 GiB`. Source: https://github.com/bytecodealliance/wasmtime/blob/main/crates/environ/src/trap_encoding.rs

---

## Appendix C. Alternatives Considered

1. **Flip native default to `wasm64` (`memory64`) inside `hd_engine`.** Gives a 256 GiB cap faster, but still pins a heap base register, emits `index >> 38` bounds checks on every access, reserves 262 GiB VA (16 GiB `memfd` for threads), copies through `hd.x`, and keeps stages isolated. Rejected by owner ("don't want silly wasm32 mem model").
2. **Use system `malloc`/`free` directly.** Cannot implement `block_of(interior_ptr)` (required by hd's cycle collector, `crossing.hd`, `tail.hd`, `text.hd`, and checked leak reports) without either adding a side hash table on every allocation or abandoning interior-pointer ownership queries.
3. **2-level 128 KiB radix tree (13+14 bits) vs 3-level 4 KiB radix tree (9+9+9 bits).** Both cover 48-bit VA (256 TiB). The 3-level tree commits only 12 KiB vs 192 KiB on small programs (protecting CompilerBench's Startup Memory round) at the cost of 1 extra load only on cold `block_of` paths.

---

## Appendix D. Today In hd

- **Default target (`wasm32`):** `crates/hd_base/src/lib.rs:122-128`, `crates/hd_driver/src/lib.rs:728,988,2213`, `crates/hd_command/src/disk.rs:268`, `selfhost/src/command/compile.hd:209`.
- **Linear-memory `low` & QBE assumptions:** `selfhost/src/low/func.hd` (`Heap`, `RefOf`, `Exchange`, `Slot`, `Pages`, `Grow`, `Data`), `selfhost/src/qbe/low.hd:186-193,280-303` (hardcoded `q.I32` refs/SP), `selfhost/src/qbe/inside.hd` (420 lines), `selfhost/src/emit/rt/object.hd:480-490` (`u32(block >> 3)` drain list), `selfhost/src/link/data.hd:387-393` & `number.hd:761,800-809` (4-byte static/vtable pointers), `selfhost/src/emit/code.hd:69` (`EMPTY_STRING = 16`), `selfhost/src/low/counted.hd:76-84` (`HeapFloor`).
- **32-bit caps:** `lib/std/rt/memory.hd:409` (`room_bytes = 0xfffe0000`), `selfhost/src/emit/rt/glue.hd:69-105` (`rt:list_buf` `I32`), `lib/std/rt/alloc.hd:839` (`shared_pages = 16 GiB`), `lib/std/rt/alloc.hd:815` (`registry_word = 0`).
- **Engine & host:** `crates/hd_engine/src/{memory.rs,layout.rs}` (`BELOW = 2 GiB`, `REACH_64 = 256 GiB`, `SharedMemory` `memfd`/temp file/`MapViewOfFile3`, `TRAPS` guard), `crates/hd_host/src/host/{reply.rs,package.rs,boundary.rs}` (`hd.x` copy, `c_heap` offset math), `crates/hd_host/src/session.rs` (`MemoryImage` 4 KiB page diffs, 32-bit relocations).
- **Spec:** `spec/lang/04-type-system.md` (`types.usize.*`, `types.num.usize-width`), `spec/lang/10-modules.md` (`module.rt.memory.*`, `module.rt.thread.heap`), `spec/cli/command-line.md` (`cli.target.*`), `spec/std/num.md` (`std-num.parse.usize-type-range`).

---

## Appendix E. Details And Implementation Phases

### Domain Checklist
- **Compiler internals:** `Target::Native` sets `ptr_bits = 64, linear_memory = false`; toolchain keys separate `"native"` from `"wasm32"`/`"wasm64"`; `Func.verify()` forbids Wasm-only ops on native; no new caps or quadratic passes; rollback via keeping Wasm targets intact until Phase 5 flip.
- **Runtime and host:** Object `HEADER` stays 8 bytes (`u32` count + `u32` desc); `release_drain` links through the dead headers and takes no memory; `grant.rs` capability checks stay unchanged; standalone executables (`hd-runtime-min`) use compact `VmCtx` + `.rodata` + OS allocator; panics, signals, stack traces, and cancellation stay identical.
- **CLI and tooling:** Native defaults to 64-bit `usize`; `--target wasm32|wasm64` and `[build] target` select Wasm output; `BREAKING.md` logs default `usize` width, `--target`, C provider `size_t` header ABI, and incompatible pre-existing durable runs / `.native` artifacts.

### Implementation Phases
1. **Phase 1 (`lane/native-64-prep`):** Fix 64-bit backend landmines (`rt:release_drain`, 8-byte static/vtable pointers, static `EMPTY_STRING` symbol, 64-bit `qbe/low.hd`, 64-bit `room_bytes()` & `rt:list_buf`). *Test:* `--target wasm64` passes native `low -> QBE` tests + `lists-past-4-gib-of-heap-wasm64.hd`.
2. **Phase 2 (`lane/engine-native-mem`):** Add `os_alloc`/`os_free`/`os_wait_u32`/`os_notify` (Linux/macOS/Windows), x86-64 `ud2` PC trap table, compact `VmCtx` (no `BELOW`/`Heap`/`SharedMemory`), and `.rodata` + 64-bit load-time fixups in `crates/hd_engine`. *Test:* `cargo test -p hd_native_engine` + Windows clippy.
3. **Phase 3 (`lane/std-os-alloc`):** Implement 2 MiB aligned-segment allocator + 3-level 4 KiB lock-free radix directory in `lib/std/rt/` (preserving `block_of`, cycle collector, threads, `checked::first_live`, `checked_report::block_at`). *Test:* `std/rt` alloc, cycle, thread, checked, and >4 GiB tests.
4. **Phase 4 (`lane/native-os-ptrs`):** Wire `Target::Native` end-to-end: first-class `Ty.Ptr` + native QBE stack `alloc8`/`alloc16` in `low`/`qbe`, zero-copy `(ptr, len)` + `reply_buf` in `hd_host` & `hd-runtime-min`, REPL `SessionInfo` v2 + journal rollback, durable `program.native`. *Test:* native engine, C host packages, REPL, durable, standalone-exe, and CompilerBench comparison.
5. **Phase 5 (`lane/native-default-64`):** Flip native default to `Target::Native`, update `spec/`, `BREAKING.md`, and conformance fixtures; measure full CompilerBench (startup, RSS, peak cycles, disk). *Test:* conformance on native + `wasm32` + `wasm64`, command suite, >4 GiB test.
6. **Phase 6 (`lane/single-binary-hd`):** Link `selfhost` compiler stages into one native 64-bit binary, retiring multi-stage `hd_driver`/`hd_stages`/`hd_stages_native`/`hd_native` Rust (~25K–35K LOC).
