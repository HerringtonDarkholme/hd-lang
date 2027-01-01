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
2. Should REPL Ctrl-C rollback past `SESSION_CAP` (64 MiB) spill the journal tail to a temp file or keep the existing 64 MiB cap notice? Recommended: keep the existing 64 MiB cap notice (`cli.repl.cap`) for parity with today, switching rollback to pure journal replay.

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
- Four minimal OS primitives in `hd_engine::os` (Linux, macOS, Windows):
  - `os_alloc(bytes, align) -> usize`: zeroed RW pages (`mmap` + slack trim on Unix; `VirtualAlloc2` with `AddressRequirements.Alignment` on Windows).
  - `os_free(ptr, bytes)`: `munmap` on Unix; `VirtualFree(ptr, 0, MEM_RELEASE)` on Windows.
  - `os_wait_u32(addr, expected, timeout_ns)` / `os_notify(addr, count)`: direct futex / striped condvar / `WaitOnAddress` on any aligned 64-bit address.
- **2 MiB aligned segments** (`SEG_SIZE = 1 << 21`): small/medium objects (`<= 32 KiB`, same 32 size classes) live inside 2 MiB segments with a 32-entry 64-KiB page descriptor table at segment offset 0. Large runs (`> 32 KiB`) use multi-page runs inside segments or direct `os_alloc` for huge blocks (`>= 1.5 MiB`).
- **3-level 4 KiB lock-free radix directory (`9 + 9 + 9 = 27` bits over `ptr >> 21`, 48-bit VA = 256 TiB)**:
  - Each level is 512 × 8B = 4 KiB (12 KiB total for small programs). Leaves are allocated lazily under a mutex and read lock-free with atomic loads.
  - Entry `0` = not heap (static `.rodata`, OS stack, foreign/arbitrary integer) -> `block_of` / `owner_of` / `checked_report::block_at` return `0` in O(1) without ever faulting. This replaces `address < HeapFloor`, `page_number >= known`, `owner_entry`, and `pages()`.
  - Entry `seg | TAG_SEGMENT` -> inspect segment header; `run_base | TAG_LARGE` -> return `run_base`.
  - `checked::first_live()` iterates registered segments in the radix tree instead of scanning `16..pages()*65536`.

### 3. Native 64-bit `low` -> QBE -> `hd_engine`
- In `selfhost/src/low/`: on `Target::Native`, `Ty.Ptr` is first-class across params, results, vars, `Op.Named`, `Load`, `Store`, and `Call`. `Op.Heap`, `Op.RefOf`, `Op.Exchange`, `Op.Pages`, `Op.Grow`, `Op.Data` are Wasm-only.
- `Op.Slot` lowers to QBE's native stack (`alloc8`/`alloc16`), removing the shadow stack (`Global.Stack`, `Body.open`/`close`, `Oframe`/`Oslot`). Hardware fiber-stack guard pages catch stack overflow.
- `qbe/inside.hd` and `Oheap` base arithmetic are skipped on native. Static `EMPTY_STRING` is a zero-header `.rodata` symbol, never integer `16`. Static records and vtable parent pointers emit full 8-byte pointers. `rt:release_drain` uses a 64-bit-safe explicit drop stack instead of `u32(block >> 3)`.
- **Compact `VmCtx`**: `r15`/`x28` points to a small per-thread `VmCtx` (few KiB, no `BELOW = 2 GiB`, no `Heap` mmap, no `SharedMemory` `memfd`) holding `STORE` (`ACTIVATION`, `HOST_CALL`, `EPOCH`, `DEADLINE`, `RAN`, `COPY`, `FILL`, `RESULTS`, `REPLY_PTR`, `REPLY_LEN`, `RODATA_BASE`) and instance globals/tables.
- **Traps without `BELOW`**: ARM64 already uses `udf #(0x100 + code)`. x86-64 emits 2-byte `ud2` and looks up faulting `rip` in a sorted `(pc_offset, trap_code)` table in `Code` (O(log n) only on cold trap).
- **`.rodata` + load-time 64-bit fixups**: Immutable static data and vtables live in a separate page-aligned mapping patched once on load (`rodata_base + off` / `code_base + off`), then marked `PROT_READ`. Code reads `rodata_base` from `VmCtx`, avoiding macOS `MAP_JIT` ±4 GiB `ADRP` range limits.

### 4. Host ABI, REPL Sessions & Durable Runs
- **Zero-copy host boundary**: Guest -> Host passes native `(ptr, len)` directly; Host -> Guest writes into a reusable `host.reply_buf: Vec<u8>` exposed via `REPLY_PTR`/`REPLY_LEN` (removing `hd.x` memory 1 and `c_heap` offset math). C providers (`host/package.rs`) and `Borrowed` spans receive real 64-bit pointers directly.
- **Threads**: Share the process VA space with one fresh `VmCtx` + fiber stack per thread; `watch` calls `os_wait_u32`/`os_notify` directly.
- **Durable runs**: Already 100% pure host-call journal replay; pin `program.native` instead of `program.wasm` and bump `RUNTIME_ABI_REVISION`.
- **REPL sessions**: 64-bit `hd.session.alloc(usize) -> usize`, 8-byte relocation patching (`SessionInfo` v2), and pure journal-replay rollback on Ctrl-C (deleting linear-memory `MemoryImage` snapshots and `Store` compaction).

## Cost

| Component | Change / Cost |
| --- | --- |
| Per-access runtime cost | Drops `heap + extuw(ref)` / `index >> 38` check; `block_of` is O(1) (3 atomic loads, cold path only) |
| Allocator memory overhead | 12 KiB committed for 3-level radix dir on small programs; 0 upfront multi-GiB VA reservation; O(live segments) |
| Trap lookup (x86-64) | O(log T) binary search on cold trap only; 0 overhead on non-trapping path; saves 2 GiB VA guard |
| Load-time `.rodata` fixups | O(F) single linear pass over static pointer relocations once at instantiation |
| Startup & RSS | Eliminates 10 GiB/262 GiB `mmap`, `BELOW` guard, `hd.x` page commit, and `SharedMemory` temp files |
| Rust / hd code | Adds ~900 lines in `hd_engine`/`std.rt`; deletes `qbe/inside.hd` (420), `SharedMemory` on native, `hd.x` copy paths, `MemoryImage` checkpoints, and unlocks retiring ~25K–35K lines of multi-stage Rust |
| Wasm size & web compiler | Unchanged (`--target wasm32|wasm64` keeps existing Wasm backend intact; web gzip stays within 2 MB cap) |

---

## Appendix A. Stress Test

1. **ASLR pointers in `block_of` / `checked_report::block_at` (static `.rodata`, OS stack, arbitrary integers).**
   - *Adversarial case:* `str_append` calls `owner_of` on a string literal in `.rodata`; `checked_report` passes arbitrary integers (e.g., `0xDEAD_BEEF_0000` or `16`) to `block_at`. Under ASLR, `.rodata` or the OS stack can sit numerically *above* or *below* `mmap` segments, breaking `address < heap`.
   - *What happens & fix:* `block_of` first checks `ptr < (1 << 48)` (or `57` on LA57) and walks the 3-level radix tree (`root[l1] -> l2 -> l3`). Unmapped, static, stack, and garbage integers hit a `0` entry at L1, L2, or L3 and return `0` without ever dereferencing `ptr`.
2. **Deep RC drop chain past 32 GiB (`rt:release_drain`).**
   - *Adversarial case:* Dropping a linked list of 1,000,000 nodes allocated at `0x0000_6000_0000_0000` (standard macOS/Linux mmap range).
   - *What happens & fix:* Today `packed(block)` does `u32(block >> 3)`, truncating the upper 29 bits and corrupting memory on the first drain. Replacing it with a per-thread 256-slot `usize` drop stack spilling to linked 4 KiB OS chunks handles any 64-bit address in O(1) amortized time with zero recursion and keeps object `HEADER` at 8 bytes.
3. **macOS Apple Silicon `MAP_JIT` distance to `.rodata`.**
   - *Adversarial case:* On macOS arm64, `code.image` is mapped with `MAP_JIT` while writable-then-RO `.rodata` is a normal `MAP_ANON` mapping. The kernel routinely places them > 4 GiB apart, so `ADRP` from `code.image` to `.rodata` fails with `"arm64 adrp target out of 4 GiB range"`.
   - *What happens & fix:* Code never uses PC-relative `ADRP` from `code.image` to `.rodata`. Instead, `VmCtx` stores `RODATA_BASE` at a fixed offset from `x28`/`r15`; code loads `RODATA_BASE + offset` (which QBE CSE/LICM hoists out of loops). Pure-byte QBE float constants with no pointers stay in `code.image` as today.
4. **Windows `VirtualAlloc2` alignment and `VirtualFree` release.**
   - *Adversarial case:* Unix over-allocates `bytes + align - page` and `munmap`s leading/trailing slack, which fails on Windows (`VirtualFree(MEM_RELEASE)` cannot free partial regions).
   - *What happens & fix:* Windows uses `VirtualAlloc2` with `MemExtendedParameterAddressRequirements` (`Alignment = 2 MiB`), returning an exact aligned base pointer with zero slack so `VirtualFree(ptr, 0, MEM_RELEASE)` always succeeds. (`VirtualAlloc2` is already imported in `crates/hd_engine/src/os/windows.rs`.)
5. **5 GiB single `List[u8]` allocation and > 4 GiB multi-threaded heap.**
   - *Adversarial case:* Allocating a 5 GiB `List[u8]` and touching the first and last bytes, plus spawning 8 threads allocating across > 4 GiB and synchronizing via `atomic_wait_u32` on a heap-allocated `AtomicU32`.
   - *What happens & fix:* `std.rt.memory.room_bytes()` returns `0xFFFF_FFFF_FFFE_0000` on 64-bit, `rt:list_buf` uses 64-bit capacities, large blocks allocate directly via `os_alloc` (registering every covered 2 MiB chunk in the radix tree), and `os_wait_u32`/`os_notify` operate directly on the 64-bit address without any 16 GiB `SharedMemory` cap.
6. **REPL Ctrl-C mid-mutation and incremental epoch relocations.**
   - *Adversarial case:* Epoch 0 binds `let mut xs = [1, 2, 3]`, epoch 1 defines a closure capturing a string literal, epoch 2 mutates `xs` and hangs in an infinite loop until Ctrl-C.
   - *What happens & fix:* Epoch 1's static string is allocated via 64-bit `hd.session.alloc` and patched with 8-byte `SessionInfo` v2 relocations. On Ctrl-C, the session drops its OS segments and replays epochs 0–1 from the journal (same path as `:reload`), restoring exact state without 4 KiB linear-memory page diffs.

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
- **Runtime and host:** Object `HEADER` stays 8 bytes (`u32` count + `u32` desc); `release_drain` uses 64-bit-safe drop stack; `grant.rs` capability checks stay unchanged; standalone executables (`hd-runtime-min`) use compact `VmCtx` + `.rodata` + OS allocator; panics, signals, stack traces, and cancellation stay identical.
- **CLI and tooling:** Native defaults to 64-bit `usize`; `--target wasm32|wasm64` and `[build] target` select Wasm output; `BREAKING.md` logs default `usize` width, `--target`, C provider `size_t` header ABI, and incompatible pre-existing durable runs / `.native` artifacts.

### Implementation Phases
1. **Phase 1 (`lane/native-64-prep`):** Fix 64-bit backend landmines (`rt:release_drain`, 8-byte static/vtable pointers, static `EMPTY_STRING` symbol, 64-bit `qbe/low.hd`, 64-bit `room_bytes()` & `rt:list_buf`). *Test:* `--target wasm64` passes native `low -> QBE` tests + `lists-past-4-gib-of-heap-wasm64.hd`.
2. **Phase 2 (`lane/engine-native-mem`):** Add `os_alloc`/`os_free`/`os_wait_u32`/`os_notify` (Linux/macOS/Windows), x86-64 `ud2` PC trap table, compact `VmCtx` (no `BELOW`/`Heap`/`SharedMemory`), and `.rodata` + 64-bit load-time fixups in `crates/hd_engine`. *Test:* `cargo test -p hd_native_engine` + Windows clippy.
3. **Phase 3 (`lane/std-os-alloc`):** Implement 2 MiB aligned-segment allocator + 3-level 4 KiB lock-free radix directory in `lib/std/rt/` (preserving `block_of`, cycle collector, threads, `checked::first_live`, `checked_report::block_at`). *Test:* `std/rt` alloc, cycle, thread, checked, and >4 GiB tests.
4. **Phase 4 (`lane/native-os-ptrs`):** Wire `Target::Native` end-to-end: first-class `Ty.Ptr` + native QBE stack `alloc8`/`alloc16` in `low`/`qbe`, zero-copy `(ptr, len)` + `reply_buf` in `hd_host` & `hd-runtime-min`, REPL `SessionInfo` v2 + journal rollback, durable `program.native`. *Test:* native engine, C host packages, REPL, durable, standalone-exe, and CompilerBench comparison.
5. **Phase 5 (`lane/native-default-64`):** Flip native default to `Target::Native`, update `spec/`, `BREAKING.md`, and conformance fixtures; measure full CompilerBench (startup, RSS, peak cycles, disk). *Test:* conformance on native + `wasm32` + `wasm64`, command suite, >4 GiB test.
6. **Phase 6 (`lane/single-binary-hd`):** Link `selfhost` compiler stages into one native 64-bit binary, retiring multi-stage `hd_driver`/`hd_stages`/`hd_stages_native`/`hd_native` Rust (~25K–35K LOC).
