# Daily goal metrics

Finished: 2026-12-13T04:36:31.223Z. Commit: 2e0cc87362945d84e5c34c9d12be1210143555ee.
Machine: ubuntu-latest, 4 CPUs (Intel(R) Xeon(R) 6975P-C).
Compiler: target/dist/hd.

299 passed, 19 failed, 0 n/a.

Timing movements of 10% or less are flagged as noise, not regressions.

## Changed since the previous run

- edit-latency: p50 check after an edit: pass 37 ms → pass 28 ms
- edit-latency: p95 check after an edit: pass 42 ms → pass 30 ms
- cold-check: median cold check, 10k lines: pass 225 ms → pass 198 ms
- test-latency: median edit-then-test: pass 118 ms → pass 131 ms
- pathological: overlapping-from: time at 4x: pass 150 ms → pass 116 ms
- pathological: deep-blocks: time at 4x: pass 127 ms → pass 106 ms
- pathological: deep-parens: time at 4x: pass 139 ms → pass 103 ms
- pathological: method-chain: time at 4x: pass 128 ms → pass 101 ms
- pathological: iterator-chain: time at 4x: pass 150 ms → pass 106 ms
- pathological: wide-list-literal: time at 4x: pass 147 ms → pass 168 ms
- pathological: wide-list-literal: peak RSS at 4x: pass 95.4 MB → pass 115.2 MB
- pathological: large-enum-match: time at 4x: pass 135 ms → pass 107 ms
- pathological: deep-generic: time at 4x: pass 136 ms → pass 100 ms
- pathological: question-chain: time at 4x: pass 126 ms → pass 105 ms
- pathological: big-file: time at 4x: pass 227 ms → pass 175 ms
- scale: list-type-nest build: pass 4.17x → pass 4.72x
- fmt: hd fmt, 10k lines: pass 25 ms → pass 20 ms
- dev-speed: geomean dev / optimized: pass 1.71x → pass 1.91x
- dev-speed: worst case dev / optimized: pass 3.15x → pass 3.50x
- startup: hd --version: wall time: pass 3.0 ms → pass 4.0 ms
- startup: hd check empty.hd, just written: wall time: pass 5.0 ms → pass 4.0 ms
- startup: hd check empty.hd, settled: wall time: pass 5.0 ms → pass 4.0 ms
- concurrency: p95 latency at N = 4 vs N = 1: fail 1.53x → pass 1.48x
- concurrency: total CPU growth exponent, N = 1 to 16: pass 0.58 → pass 0.50
- disk: artifacts per worktree: pass 0.0 MB → pass 0.1 MB
- proptest-perf: time to shrink a known failure: pass 0.0 ms → pass 4.0 ms
- unit-test-perf: 1,000 unit tests, warm: pass 52 ms → pass 58 ms
- integration-test-perf: setup per integration test program: pass 1.1 ms → pass 0.8 ms
- integration-test-perf: total time growth in programs: pass 0.464 → pass 0.275
- integration-test-perf: cost per doc test: pass 5.0 ms → pass 5.9 ms
- runtime: geomean hd / Node: pass 0.22x → pass 0.26x
- runtime: sum: hd / Node: pass 0.08x → pass 0.10x
- runtime: map: hd / Node: pass 0.47x → pass 0.75x
- allocations: list loop, bytes per iteration: pass 0.00 B/iter → fail -
- allocations: map loop, bytes per iteration: pass 0.02 B/iter → fail -
- size-startup-heap: tiny program, release Wasm size: fail 5102 B → fail 49000 B
- host-call-overhead: Console println, per call: fail 1.8 µs → fail 1.2 µs
- host-call-overhead: Fs read_text!, per call: pass 4.0 µs → pass 2.9 µs
- host-call-overhead: serde boundary (list_dir!), per call: fail 10 µs → fail 7.0 µs
- suspension-overhead: all! of two ready tasks, throughput: pass 16.0M/s → pass 20.0M/s
- serde-throughput: JSON decode, hd / Node MB/s: fail 0.25x → fail 0.12x
- text-throughput: split, hd / Node MB/s: pass 1.93x → pass 1.65x
- text-throughput: regex find_all, hd / Node MB/s: pass 0.56x → fail 0.43x
- dead-code: Wasm bytes per 1,000 lines: pass 5206 B → pass 7919 B
- conformance: pass rate, known failures excluded: pass 100.0% → fail 94.7%
- conformance: listed known failures: pass 0 → fail 164

## Pillar 1

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| edit-latency | p50 check after an edit | 28 ms | ≤ 50 ms | PASS |  |
| edit-latency | p95 check after an edit | 30 ms | ≤ 200 ms | PASS |  |
| cold-check | median cold check, 10k lines | 198 ms | ≤ 1000 ms | PASS |  |
| test-latency | median edit-then-test | 131 ms | ≤ 300 ms | PASS |  |
| mistakes | programs with exactly one diagnostic | 98.5% | ≥ 95.0% | PASS | 67 of 68 |
| mistakes | one diagnostic with the expected code | 98.5% | ≥ 95.0% | PASS | 67 of 68; first misses: map-new |
| mistakes | fix-it makes hd check pass | 52.9% | ≥ 80.0% | FAIL | 36 of 68 resolved; 36 offered a fix-it |
| mistakes | largest diagnostic text (bytes / 4) | 70 tokens | ≤ 60 tokens | FAIL | largest: mut-on-binding-type; median 35 tokens, 139 B; 64 of 68 within |
| mistakes | largest diagnostic JSON (bytes / 4) | 184 tokens | ≤ 60 tokens | FAIL | largest: interpolate-optional, 735 B; median 76 tokens, 303 B; 67 diagnostics |
| answer-size | hd doc of a data type | 153 B | ≤ 1000 B | PASS |  |
| answer-size | one failing hd test, text | 319 B | ≤ 800 B | PASS |  |
| answer-size | one failing test, JSON object | 139 B | ≤ 400 B | PASS |  |
| answer-size | one diagnostic, JSON object | 159 B | ≤ 600 B | PASS |  |
| determinism | inputs with byte-identical output | 8 of 8 | all identical | PASS |  |
| pathological | overlapping-from: time at 4x | 116 ms | ≤ 2000 ms | PASS |  |
| pathological | overlapping-from: peak RSS at 4x | 97.6 MB | ≤ 200.0 MB | PASS |  |
| pathological | overlapping-from: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 105.0 → 116.0 ms, start-up 103.0 ms |
| pathological | deep-blocks: time at 4x | 106 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-blocks: peak RSS at 4x | 90.0 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-blocks: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 103.0 → 106.0 ms, start-up 103.0 ms |
| pathological | deep-parens: time at 4x | 103 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-parens: peak RSS at 4x | 85.6 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-parens: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 103.0 → 103.0 ms, start-up 103.0 ms |
| pathological | method-chain: time at 4x | 101 ms | ≤ 2000 ms | PASS |  |
| pathological | method-chain: peak RSS at 4x | 91.5 MB | ≤ 200.0 MB | PASS |  |
| pathological | method-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 104.0 → 101.0 ms, start-up 103.0 ms |
| pathological | iterator-chain: time at 4x | 106 ms | ≤ 2000 ms | PASS |  |
| pathological | iterator-chain: peak RSS at 4x | 89.4 MB | ≤ 200.0 MB | PASS |  |
| pathological | iterator-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 107.0 → 106.0 ms, start-up 103.0 ms |
| pathological | wide-list-literal: time at 4x | 168 ms | ≤ 2000 ms | PASS |  |
| pathological | wide-list-literal: peak RSS at 4x | 115.2 MB | ≤ 200.0 MB | PASS |  |
| pathological | wide-list-literal: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 132.0 → 168.0 ms, start-up 103.0 ms |
| pathological | large-enum-match: time at 4x | 107 ms | ≤ 2000 ms | PASS |  |
| pathological | large-enum-match: peak RSS at 4x | 91.7 MB | ≤ 200.0 MB | PASS |  |
| pathological | large-enum-match: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 104.0 → 107.0 ms, start-up 103.0 ms |
| pathological | deep-generic: time at 4x | 100 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-generic: peak RSS at 4x | 85.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-generic: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 105.0 → 100.0 ms, start-up 103.0 ms |
| pathological | question-chain: time at 4x | 105 ms | ≤ 2000 ms | PASS |  |
| pathological | question-chain: peak RSS at 4x | 94.7 MB | ≤ 200.0 MB | PASS |  |
| pathological | question-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 107.0 → 105.0 ms, start-up 103.0 ms |
| pathological | big-file: time at 4x | 175 ms | ≤ 2000 ms | PASS |  |
| pathological | big-file: peak RSS at 4x | 135.0 MB | ≤ 200.0 MB | PASS |  |
| pathological | big-file: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 133.0 → 175.0 ms, start-up 103.0 ms |
| scale | fn-items check | 4.11x | ≤ 5x | PASS | hashes 167296 → 686762 (4.11x, limit 5.00x) |
| scale | fn-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 24500 → 98000 (4.00x, limit 5.00x) |
| scale | fn-items build | 4.07x | ≤ 5x | PASS | hashes 536735 → 2182999 (4.07x, limit 5.00x) |
| scale | bang-chain check | 4.11x | ≤ 5x | PASS | hashes 161882 → 664652 (4.11x, limit 5.00x) |
| scale | bang-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 20500 → 82000 (4.00x, limit 5.00x) |
| scale | bang-chain build | 4.07x | ≤ 5x | PASS | hashes 506229 → 2060900 (4.07x, limit 5.00x) |
| scale | struct-items check | 4.10x | ≤ 5x | PASS | hashes 166762 → 683341 (4.10x, limit 5.00x) |
| scale | struct-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 48000 → 192000 (4.00x, limit 5.00x) |
| scale | struct-items build | 4.02x | ≤ 5x | PASS | hashes 708708 → 2852117 (4.02x, limit 5.00x) |
| scale | enum-items check | 4.07x | ≤ 5x | PASS | hashes 447528 → 1821404 (4.07x, limit 5.00x) |
| scale | enum-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 94000 → 376000 (4.00x, limit 5.00x) |
| scale | enum-items build | 4.03x | ≤ 5x | PASS | hashes 1484380 → 5986341 (4.03x, limit 5.00x) |
| scale | trait-items check | 4.03x | ≤ 5x | PASS | hashes 826672 → 3328874 (4.03x, limit 5.00x) |
| scale | trait-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 90000 → 360000 (4.00x, limit 5.00x) |
| scale | trait-items build | 4.04x | ≤ 5x | PASS | hashes 1792361 → 7246449 (4.04x, limit 5.00x) |
| scale | impl-methods check | 4.14x | ≤ 5x | PASS | hashes 237908 → 985643 (4.14x, limit 5.00x) |
| scale | impl-methods fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 34000 → 136000 (4.00x, limit 5.00x) |
| scale | impl-methods build | 4.07x | ≤ 5x | PASS | hashes 782153 → 3181171 (4.07x, limit 5.00x) |
| scale | traits-of-one-struct check | 4.06x | ≤ 5x | PASS | hashes 592674 → 2404721 (4.06x, limit 5.00x) |
| scale | traits-of-one-struct fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 58500 → 234000 (4.00x, limit 5.00x) |
| scale | traits-of-one-struct build | 4.06x | ≤ 5x | PASS | hashes 1202125 → 4883030 (4.06x, limit 5.00x) |
| scale | impls-of-one-trait check | 4.07x | ≤ 5x | PASS | hashes 520871 → 2117838 (4.07x, limit 5.00x) |
| scale | impls-of-one-trait fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 58500 → 234000 (4.00x, limit 5.00x) |
| scale | impls-of-one-trait build | 4.03x | ≤ 5x | PASS | hashes 1529092 → 6169612 (4.03x, limit 5.00x) |
| scale | operator-impls check | 4.05x | ≤ 5x | PASS | hashes 653400 → 2643653 (4.05x, limit 5.00x) |
| scale | operator-impls fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 92000 → 368000 (4.00x, limit 5.00x) |
| scale | operator-impls build | 4.03x | ≤ 5x | PASS | hashes 1576257 → 6358767 (4.03x, limit 5.00x) |
| scale | derive-items check | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | derive-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 82000 → 328000 (4.00x, limit 5.00x) |
| scale | derive-items build | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | dyn-values check | 4.04x | ≤ 5x | PASS | hashes 748922 → 3029069 (4.04x, limit 5.00x) |
| scale | dyn-values fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 62000 → 248000 (4.00x, limit 5.00x) |
| scale | dyn-values build | 4.01x | ≤ 5x | PASS | hashes 6460470 → 25877895 (4.01x, limit 5.00x) |
| scale | consts check | 4.18x | ≤ 5x | PASS | hashes 45176 → 188675 (4.18x, limit 5.00x) |
| scale | consts fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | consts build | 4.03x | ≤ 5x | PASS | hashes 264096 → 1063509 (4.03x, limit 5.00x) |
| scale | local-items check | 4.06x | ≤ 5x | PASS | hashes 498295 → 2024448 (4.06x, limit 5.00x) |
| scale | local-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 79500 → 318000 (4.00x, limit 5.00x) |
| scale | local-items build | 4.04x | ≤ 5x | PASS | hashes 1409976 → 5692848 (4.04x, limit 5.00x) |
| scale | syntax-items check | 4.01x | ≤ 5x | PASS | held_types 2394 → 9594 (4.01x, limit 5.00x) |
| scale | syntax-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 321000 → 1284000 (4.00x, limit 5.00x) |
| scale | syntax-items build | 4.01x | ≤ 5x | PASS | held_types 2394 → 9594 (4.01x, limit 5.00x) |
| scale | struct-chain check | 4.15x | ≤ 5x | PASS | hashes 124073 → 515481 (4.15x, limit 5.00x) |
| scale | struct-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 21000 → 84000 (4.00x, limit 5.00x) |
| scale | struct-chain-values check | 4.09x | ≤ 5x | PASS | hashes 98781 → 403691 (4.09x, limit 5.00x) |
| scale | struct-chain-values fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | struct-chain-values build | 4.03x | ≤ 5x | PASS | hashes 230800 → 929055 (4.03x, limit 5.00x) |
| scale | modules check | 4.02x | ≤ 5x | PASS | hashes 827487 → 3324087 (4.02x, limit 5.00x) |
| scale | modules fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 36000 → 144000 (4.00x, limit 5.00x) |
| scale | modules build | 4.03x | ≤ 5x | PASS | hashes 1204275 → 4853299 (4.03x, limit 5.00x) |
| scale | use-names check | 4.10x | ≤ 5x | PASS | hashes 175774 → 719819 (4.10x, limit 5.00x) |
| scale | use-names fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 36000 → 144000 (4.00x, limit 5.00x) |
| scale | use-names build | 4.06x | ≤ 5x | PASS | hashes 545816 → 2216907 (4.06x, limit 5.00x) |
| scale | generic-fns check | 4.07x | ≤ 5x | PASS | hashes 253008 → 1030963 (4.07x, limit 5.00x) |
| scale | generic-fns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 41500 → 166000 (4.00x, limit 5.00x) |
| scale | generic-fns build | 4.04x | ≤ 5x | PASS | hashes 927899 → 3747191 (4.04x, limit 5.00x) |
| scale | generic-params check | 4.04x | ≤ 5x | PASS | hashes 12296 → 49720 (4.04x, limit 5.00x) |
| scale | generic-params fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 2500 → 10000 (4.00x, limit 5.00x) |
| scale | generic-params build | 4.02x | ≤ 5x | PASS | hashes 20857 → 83754 (4.02x, limit 5.00x) |
| scale | param-bounds check | 4.07x | ≤ 5x | PASS | hashes 44357 → 180536 (4.07x, limit 5.00x) |
| scale | param-bounds fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 7100 → 28400 (4.00x, limit 5.00x) |
| scale | param-bounds build | 4.04x | ≤ 5x | PASS | hashes 55902 → 225638 (4.04x, limit 5.00x) |
| scale | type-defaults check | 4.01x | ≤ 5x | PASS | hashes 999672 → 4008008 (4.01x, limit 5.00x) |
| scale | type-defaults fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 118000 → 472000 (4.00x, limit 5.00x) |
| scale | type-defaults build | 4.03x | ≤ 5x | PASS | hashes 2095705 → 8436747 (4.03x, limit 5.00x) |
| scale | alias-chain check | 4.00x | ≤ 5x | PASS | type_nodes 3399 → 13599 (4.00x, limit 5.00x) |
| scale | alias-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 9200 → 36800 (4.00x, limit 5.00x) |
| scale | alias-chain build | 4.00x | ≤ 5x | PASS | type_nodes 3399 → 13599 (4.00x, limit 5.00x) |
| scale | row-chain check | 4.09x | ≤ 5x | PASS | hashes 194391 → 794647 (4.09x, limit 5.00x) |
| scale | row-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 35000 → 140000 (4.00x, limit 5.00x) |
| scale | row-chain build | 4.06x | ≤ 5x | PASS | hashes 585688 → 2376529 (4.06x, limit 5.00x) |
| scale | row-traits check | 4.00x | ≤ 5x | PASS | scope_probes 2200 → 8800 (4.00x, limit 5.00x) |
| scale | row-traits fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 7400 → 29600 (4.00x, limit 5.00x) |
| scale | row-traits build | 4.00x | ≤ 5x | PASS | scope_probes 2200 → 8800 (4.00x, limit 5.00x) |
| scale | closures check | 4.04x | ≤ 5x | PASS | hashes 156502 → 631716 (4.04x, limit 5.00x) |
| scale | closures fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 28000 → 112000 (4.00x, limit 5.00x) |
| scale | closures build | 4.02x | ≤ 5x | PASS | hashes 872216 → 3502693 (4.02x, limit 5.00x) |
| scale | generic-local-fns check | 4.11x | ≤ 5x | PASS | hashes 194784 → 799970 (4.11x, limit 5.00x) |
| scale | generic-local-fns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 42000 → 168000 (4.00x, limit 5.00x) |
| scale | generic-local-fns build | 4.03x | ≤ 5x | PASS | hashes 1128584 → 4549844 (4.03x, limit 5.00x) |
| scale | let-statements check | 4.07x | ≤ 5x | PASS | hashes 33301 → 135669 (4.07x, limit 5.00x) |
| scale | let-statements fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 20000 → 80000 (4.00x, limit 5.00x) |
| scale | let-statements build | 4.09x | ≤ 5x | PASS | hashes 287186 → 1175337 (4.09x, limit 5.00x) |
| scale | matches check | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | matches fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 47000 → 188000 (4.00x, limit 5.00x) |
| scale | matches build | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | enum-arms check | 4.25x | ≤ 5x | PASS | hashes 51257 → 217687 (4.25x, limit 5.00x) |
| scale | enum-arms fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 22500 → 90000 (4.00x, limit 5.00x) |
| scale | enum-arms build | 4.05x | ≤ 5x | PASS | hashes 219922 → 889909 (4.05x, limit 5.00x) |
| scale | tuple-patterns check | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | tuple-patterns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 27500 → 110000 (4.00x, limit 5.00x) |
| scale | tuple-patterns build | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | range-patterns check | 4.08x | ≤ 5x | PASS | hashes 226751 → 924841 (4.08x, limit 5.00x) |
| scale | range-patterns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 59000 → 236000 (4.00x, limit 5.00x) |
| scale | range-patterns build | 4.04x | ≤ 5x | PASS | hashes 943972 → 3809177 (4.04x, limit 5.00x) |
| scale | wide-struct check | 4.14x | ≤ 5x | PASS | hashes 39663 → 164292 (4.14x, limit 5.00x) |
| scale | wide-struct fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 27000 → 108000 (4.00x, limit 5.00x) |
| scale | wide-struct build | 4.02x | ≤ 5x | PASS | hashes 269631 → 1082650 (4.02x, limit 5.00x) |
| scale | call-args check | 4.04x | ≤ 5x | PASS | hashes 4380 → 17686 (4.04x, limit 5.00x) |
| scale | call-args fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 2400 → 9600 (4.00x, limit 5.00x) |
| scale | call-args build | 4.02x | ≤ 5x | PASS | hashes 23460 → 94370 (4.02x, limit 5.00x) |
| scale | binary-chain check | 4.00x | ≤ 5x | PASS | lexed_bytes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | binary-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | binary-chain build | 4.01x | ≤ 5x | PASS | hashes 38251 → 153388 (4.01x, limit 5.00x) |
| scale | interpolation check | 4.00x | ≤ 5x | PASS | lexed_bytes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | interpolation fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | interpolation build | 4.07x | ≤ 5x | PASS | hashes 885197 → 3601041 (4.07x, limit 5.00x) |
| scale | list-literal check | 4.00x | ≤ 5x | PASS | join_work 500 → 2000 (4.00x, limit 5.00x) |
| scale | list-literal fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 6000 → 24000 (4.00x, limit 5.00x) |
| scale | list-literal build | 4.00x | ≤ 5x | PASS | hashes 556298 → 2227236 (4.00x, limit 5.00x) |
| scale | method-chain check | 4.00x | ≤ 5x | PASS | trait_lookup 500 → 2000 (4.00x, limit 5.00x) |
| scale | method-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 8000 → 32000 (4.00x, limit 5.00x) |
| scale | method-chain build | 4.00x | ≤ 5x | PASS | trait_lookup 500 → 2000 (4.00x, limit 5.00x) |
| scale | pipe-chain check | 4.00x | ≤ 5x | PASS | scope_probes 500 → 2000 (4.00x, limit 5.00x) |
| scale | pipe-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 3500 → 14000 (4.00x, limit 5.00x) |
| scale | pipe-chain build | 4.00x | ≤ 5x | PASS | scope_probes 500 → 2000 (4.00x, limit 5.00x) |
| scale | question-chain check | 4.00x | ≤ 5x | PASS | scope_probes 500 → 2000 (4.00x, limit 5.00x) |
| scale | question-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 8500 → 34000 (4.00x, limit 5.00x) |
| scale | question-chain build | 4.00x | ≤ 5x | PASS | scope_probes 500 → 2000 (4.00x, limit 5.00x) |
| scale | if-nest check | 12.08x | ≤ 15.11x | PASS | lexed_bytes 1520 → 18368 (12.08x, limit 15.11x) |
| scale | if-nest fmt | 12.08x | ≤ 15.11x | PASS | lexed_bytes 1520 → 18368 (12.08x, limit 15.11x) |
| scale | if-nest build | 12.08x | ≤ 15.11x | PASS | lexed_bytes 1520 → 18368 (12.08x, limit 15.11x) |
| scale | block-nest check | 12.23x | ≤ 15.29x | PASS | lexed_bytes 2240 → 27392 (12.23x, limit 15.29x) |
| scale | block-nest fmt | 12.23x | ≤ 15.29x | PASS | lexed_bytes 2240 → 27392 (12.23x, limit 15.29x) |
| scale | block-nest build | 12.23x | ≤ 15.29x | PASS | lexed_bytes 2240 → 27392 (12.23x, limit 15.29x) |
| scale | for-nest check | 11.60x | ≤ 14.5x | PASS | lexed_bytes 1616 → 18752 (11.60x, limit 14.50x) |
| scale | for-nest fmt | 11.60x | ≤ 14.5x | PASS | lexed_bytes 1616 → 18752 (11.60x, limit 14.50x) |
| scale | for-nest build | 11.60x | ≤ 14.5x | PASS | lexed_bytes 1616 → 18752 (11.60x, limit 14.50x) |
| scale | while-nest check | 12.08x | ≤ 15.11x | PASS | lexed_bytes 1520 → 18368 (12.08x, limit 15.11x) |
| scale | while-nest fmt | 12.08x | ≤ 15.11x | PASS | lexed_bytes 1520 → 18368 (12.08x, limit 15.11x) |
| scale | while-nest build | 12.08x | ≤ 15.11x | PASS | lexed_bytes 1520 → 18368 (12.08x, limit 15.11x) |
| scale | match-nest check | 12.83x | ≤ 16.03x | PASS | lexed_bytes 4176 → 53568 (12.83x, limit 16.03x) |
| scale | match-nest fmt | 12.83x | ≤ 16.03x | PASS | lexed_bytes 4176 → 53568 (12.83x, limit 16.03x) |
| scale | match-nest build | 12.83x | ≤ 16.03x | PASS | lexed_bytes 4176 → 53568 (12.83x, limit 16.03x) |
| scale | closure-nest check | 9.16x | ≤ 11.45x | PASS | lexed_bytes 930 → 8520 (9.16x, limit 11.45x) |
| scale | closure-nest fmt | 9.16x | ≤ 11.45x | PASS | lexed_bytes 930 → 8520 (9.16x, limit 11.45x) |
| scale | closure-nest build | 9.16x | ≤ 11.45x | PASS | lexed_bytes 930 → 8520 (9.16x, limit 11.45x) |
| scale | option-nest check | 4.20x | ≤ 5x | PASS | hashes 1723 → 7229 (4.20x, limit 5.00x) |
| scale | option-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | option-nest build | 4.00x | ≤ 5x | PASS | hashes 13460 → 53906 (4.00x, limit 5.00x) |
| scale | list-type-nest check | 4.11x | ≤ 5x | PASS | hashes 5667 → 23275 (4.11x, limit 5.00x) |
| scale | list-type-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | list-type-nest build | 4.72x | ≤ 5x | PASS | hashes 410382 → 1938828 (4.72x, limit 5.00x) |
| scale | generic-nest check | 4.30x | ≤ 5x | PASS | hashes 1160 → 4985 (4.30x, limit 5.00x) |
| scale | generic-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-nest build | 4.62x | ≤ 5x | PASS | hashes 6159 → 28447 (4.62x, limit 5.00x) |
| scale | paren-nest check | 3.61x | ≤ 5x | PASS | allocs 371 → 1341 (3.61x, limit 5.00x) |
| scale | paren-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | paren-nest build | 3.78x | ≤ 5x | PASS | hashes 1248 → 4717 (3.78x, limit 5.00x) |
| scale | arith-nest check | 4.00x | ≤ 5x | PASS | hashes 420 → 1679 (4.00x, limit 5.00x) |
| scale | arith-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | arith-nest build | 4.71x | ≤ 5x | PASS | hashes 6471 → 30506 (4.71x, limit 5.00x) |
| scale | bool-nest check | 3.95x | ≤ 5x | PASS | hashes 377 → 1490 (3.95x, limit 5.00x) |
| scale | bool-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | bool-nest build | 4.32x | ≤ 5x | PASS | hashes 3845 → 16624 (4.32x, limit 5.00x) |
| scale | bit-nest check | 4.00x | ≤ 5x | PASS | lexed_bytes 512 → 2048 (4.00x, limit 5.00x) |
| scale | bit-nest fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 512 → 2048 (4.00x, limit 5.00x) |
| scale | bit-nest build | 4.17x | ≤ 5x | PASS | hashes 11588 → 48342 (4.17x, limit 5.00x) |
| scale | tuple-nest check | 4.13x | ≤ 5x | PASS | hashes 1912 → 7891 (4.13x, limit 5.00x) |
| scale | tuple-nest fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 336 → 1344 (4.00x, limit 5.00x) |
| scale | tuple-nest build | 4.01x | ≤ 5x | PASS | hashes 13402 → 53710 (4.01x, limit 5.00x) |
| scale | tuple-nest-string check | 4.09x | ≤ 5x | PASS | hashes 1934 → 7914 (4.09x, limit 5.00x) |
| scale | tuple-nest-string fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 384 → 1536 (4.00x, limit 5.00x) |
| scale | tuple-nest-string build | 4.31x | ≤ 5x | PASS | control 406 → 1750 (4.31x, limit 5.00x) |
| scale | if-expr-nest check | 3.75x | ≤ 5x | PASS | hashes 361 → 1354 (3.75x, limit 5.00x) |
| scale | if-expr-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | if-expr-nest build | 3.87x | ≤ 5x | PASS | use_facts 718 → 2782 (3.87x, limit 5.00x) |
| scale | call-nest check | 3.82x | ≤ 5x | PASS | hashes 528 → 2019 (3.82x, limit 5.00x) |
| scale | call-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | call-nest build | 3.21x | ≤ 5x | PASS | hashes 4070 → 13079 (3.21x, limit 5.00x) |
| scale | index-nest check | 4.02x | ≤ 5x | PASS | hashes 2952 → 11871 (4.02x, limit 5.00x) |
| scale | index-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | index-nest build | 4.00x | ≤ 5x | PASS | use_facts 1472 → 5888 (4.00x, limit 5.00x) |
| scale | fn-nest check | 10.74x | ≤ 13.42x | PASS | lexed_bytes 1824 → 19584 (10.74x, limit 13.42x) |
| scale | fn-nest fmt | 10.74x | ≤ 13.42x | PASS | lexed_bytes 1824 → 19584 (10.74x, limit 13.42x) |
| scale | fn-nest build | 10.74x | ≤ 13.42x | PASS | lexed_bytes 1824 → 19584 (10.74x, limit 13.42x) |
| scale | module-path-nest check | 10.95x | ≤ 14.36x | PASS | lexed_bytes 1326 → 14526 (10.95x, limit 14.36x) |
| scale | module-path-nest fmt | 11.49x | ≤ 14.36x | PASS | lexed_bytes 1231 → 14143 (11.49x, limit 14.36x) |
| scale | module-path-nest build | 10.95x | ≤ 14.36x | PASS | lexed_bytes 1326 → 14526 (10.95x, limit 14.36x) |
| scale | coverage: node kinds | 122/122 | 122/122 | PASS | exempt: Error |
| scale | coverage: node kinds repeated | 113/122 | reported | PASS | in no repeat shape: ReturnStmt, RangeExpr, LogicalOrExpr, LogicalAndExpr, BitwiseOrExpr, BitwiseXorExpr, BitwiseAndExpr, ShiftExpr, WhileExpr; exempt: Error |
| scale | coverage: node kinds nested | 59/122 | reported | PASS | in no nest shape: EnumDecl, TraitDecl, ImplDecl, TypeDecl, TestsBlock, Decorator, DefaultValue, ConstParameter, LifetimeParameter, BoundList, WhereClause, WhereBound, TypeDefault, ConstArgument, AssociatedTypeBinding, NamedArgument, EmbeddedField, EnumVariant, VariantSharedData, AssociatedTypeDecl, Derivation, DiscardStmt, BreakStmt, ContinueStmt, UsingStmt, ElseIfClause, MatchGuard, PipeExpr, RefExpr, DerefExpr, PowerExpr, TryExpr, SuspendExpr, PathExpr, TypeArgsExpr, TrailingCallExpr, PlaceholderExpr, MapExpr, MapEntry, SpreadExpr, ComprehensionExpr, ComprehensionFor, ComprehensionIf, ContextExpr, ContextEntry, Interpolation, LiteralPattern, NamedPattern, DataPattern, DataPatternField, SpreadPattern, RangePattern, DynType, ImplType, RefType, UnionType, ParenType, FunctionType, ProjectionType, ContextType, RestType, InferType, MarkerBound; exempt: Error |
| recheck-precision | modules rechecked, private body edit | 1 | ≤ 1 | PASS |  |
| recheck-precision | modules rechecked, public signature edit | 3 | ≤ 3 | PASS | m004 and its dependents |
| errors-per-run | semantic: 10 mistakes reported once | 10 of 10 | all, once | PASS | 0 reported twice or more; 0 on other lines |
| errors-per-run | mixed: 10 mistakes reported once | 10 of 10 | all, once | PASS | 0 reported twice or more; 0 on other lines |
| diag-location | diagnostics on the mistake's line | 97.1% | ≥ 95.0% | PASS | 66 of 68; misses: map-new@none, operator-line-break@9 |
| fixit-safety | fix-its that add no error | 100.0% | ≥ 100.0% | PASS | 36 of 36 safe |
| fmt | hd fmt, 10k lines | 20 ms | ≤ 200 ms | PASS |  |
| fmt | second hd fmt changes nothing | no change | idempotent | PASS |  |
| check-cost | checked run time / unchecked run time | 2.24x | ≤ 1.30x | FAIL | median of 7 interleaved paired ratios; checked 270 ms, unchecked 120 ms |
| dev-speed | geomean dev / optimized | 1.91x | ≤ 4.00x | PASS | fib 0.94x, sum 2.76x, string-build 3.50x, map 1.68x, sort 1.65x |
| dev-speed | worst case dev / optimized | 3.50x | ≤ 10.00x | PASS | string-build |

## Pillar 2

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| resources | warm check, 10k lines: CPU time | 0.0 ms | ≤ 200 ms | PASS |  |
| resources | warm check, 10k lines: peak RSS | 26.2 MB | ≤ 50.0 MB | PASS |  |
| resources | check, small, cold | 0.15 CPU-s, 95.7 MB | completes ≤ 30 s | PASS | wall 97 ms |
| resources | check, small, warm | 0.00 CPU-s, 26.2 MB | completes ≤ 30 s | PASS | wall 5.0 ms |
| resources | test, small, cold | 1.04 CPU-s, 209.6 MB | completes ≤ 30 s | PASS | wall 592 ms |
| resources | test, small, warm | 0.01 CPU-s, 53.7 MB | completes ≤ 30 s | PASS | wall 19 ms |
| resources | build, small, cold | 0.94 CPU-s, 190.1 MB | completes ≤ 30 s | PASS | wall 528 ms |
| resources | build, small, warm | 0.00 CPU-s, 26.2 MB | completes ≤ 30 s | PASS | wall 7.0 ms |
| resources | check, 10k, cold | 0.39 CPU-s, 127.8 MB | completes ≤ 30 s | PASS | wall 215 ms |
| resources | check, 10k, warm | 0.00 CPU-s, 26.2 MB | completes ≤ 30 s | PASS | wall 7.0 ms |
| resources | test, 10k, cold | 1.58 CPU-s, 265.8 MB | completes ≤ 30 s | PASS | wall 930 ms |
| resources | test, 10k, warm | 0.05 CPU-s, 66.0 MB | completes ≤ 30 s | PASS | wall 37 ms |
| resources | build, 10k, cold | 0.93 CPU-s, 192.1 MB | completes ≤ 30 s | PASS | wall 526 ms |
| resources | build, 10k, warm | 0.00 CPU-s, 26.6 MB | completes ≤ 30 s | PASS | wall 7.0 ms |
| resources | check, 50k, cold | 1.25 CPU-s, 282.7 MB | completes ≤ 150 s | PASS | wall 658 ms |
| resources | check, 50k, warm | 0.00 CPU-s, 32.5 MB | completes ≤ 150 s | PASS | wall 9.0 ms |
| resources | test, 50k, cold | 4.11 CPU-s, 539.6 MB | completes ≤ 150 s | PASS | wall 2483 ms |
| resources | test, 50k, warm | 0.17 CPU-s, 119.7 MB | completes ≤ 150 s | PASS | wall 108 ms |
| resources | build, 50k, cold | 0.98 CPU-s, 202.6 MB | completes ≤ 150 s | PASS | wall 556 ms |
| resources | build, 50k, warm | 0.00 CPU-s, 30.4 MB | completes ≤ 150 s | PASS | wall 9.0 ms |
| long-session | RSS growth, REPL inputs 100 to 1000 | 32.5 MB | ≤ 22.0 MB | FAIL | RSS 139.0 MB at input 100, 148.8 MB at input 1000; build per input 148 ms at 50, 134 ms at 1000; 4 KiB pages |
| startup | hd --version: wall time | 4.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: peak RSS | 9.6 MB | ≤ 10.0 MB | PASS |  |
| startup | hd check empty.hd, just written: wall time | 4.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: peak RSS | 17.3 MB | ≤ 10.0 MB | FAIL |  |
| startup | hd check empty.hd, settled: wall time | 4.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: peak RSS | 17.2 MB | ≤ 10.0 MB | FAIL |  |
| concurrency | p95 latency at N = 4 vs N = 1 | 1.48x | ≤ 1.50x | PASS | p95 105 ms at N = 1; 4 cores; total CPU 250 ms |
| concurrency | p95 latency at N = 16 vs N = 1 | 2.90x | ≤ 6.00x | PASS | p95 105 ms at N = 1; 4 cores; total CPU 680 ms |
| concurrency | total CPU growth exponent, N = 1 to 16 | 0.50 | &lt; 1.00 (sublinear) | PASS | 170 ms at N = 1, 680 ms at N = 16 |
| disk | artifacts per worktree | 0.1 MB | ≤ 10.0 MB | PASS | 10 files; HD_CACHE 23.2 MB, shared per user, not counted |
| disk | toolchain, once per machine | 36.9 MB | recorded, no target | PASS | toolchain files: /home/runner/work/hd-lang/hd-lang/target/dist/hd |
| parallel-speedup | speedup, 50k lines, 4 threads vs 1 | 2.31x | ≥ 2.40x | FAIL | by --jobs |
| cache-contention | dependency cache, 8 concurrent fetches: no corruption | intact | no corruption | PASS |  |
| cache-contention | dependency cache, 8 concurrent fetches: fetched once | 2 | ≤ 2, one check's connections | PASS | connections to the remote |
| cache-contention | compilation cache, 8 concurrent checks: no corruption | intact | no corruption | PASS |  |
| cache-contention | compilation cache, 8 concurrent checks: written once | 36 files | the files of one check's cache | PASS | one check alone: 36 files |
| cache-growth | cache size after 100 edits, cap 5 MB | 4.4 MB | ≤ 5.0 MB | PASS | cap set by HD_CACHE_MAX_SIZE |
| io-per-check | source files read, warm check after one edit | 1 | ≤ 1 | PASS | 80 stat'ed; 79 source files; edited src/m039.hd |
| fetch-dedup | connections to the remote, 4 worktrees | 2 | = the first worktree's | PASS | the first worktree's: 2 |

## Pillar 3

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| proptest-perf | property cases per second | - | ≥ 100k/s | FAIL | the property suite (package 1, hd test --seed 7) exited 101: error: src/lib.hd:22:5: unsatisfied-trait-bound: Order does not implement Clone |
| proptest-perf | time to shrink a known failure | 4.0 ms | ≤ 1000 ms | PASS | shrink=500 minus shrink=0, median of 3 |
| unit-test-perf | 1,000 unit tests, warm | 58 ms | ≤ 1000 ms | PASS | the run reports 1000 of 1000 passed |
| unit-test-perf | overhead per unit test | 0.0 ms | ≤ 1.0 ms | PASS | 100 tests: 20 ms |
| integration-test-perf | setup per integration test program | 0.8 ms | ≤ 20 ms | PASS | 10 programs: 28 ms for 21 tests, 1.3 ms per test |
| integration-test-perf | total time growth in programs | 0.275 | exponent &lt; 1 (sublinear) | PASS | beyond the 0-program run: 9.0 ms at 2, 14 ms at 10 programs |
| integration-test-perf | cost per doc test | 5.9 ms | ≤ 20 ms | PASS | 10 doc tests: 73 ms; the run reports 11 of 11 passed |
| runtime | geomean hd / Node | 0.26x | ≤ 1.50x | PASS | 5 cases |
| runtime | fib: hd / Node | 0.46x | ≤ 3.00x | PASS | hd 2.7 ms (p10 2.7, p90 2.7), Node 5.9 ms; release build, run as hd FILE.cwasm |
| runtime | sum: hd / Node | 0.10x | ≤ 3.00x | PASS | hd 4.1 ms (p10 3.9, p90 4.2), Node 41 ms; release build, run as hd FILE.cwasm |
| runtime | string-build: hd / Node | 0.16x | ≤ 3.00x | PASS | hd 0.8 ms (p10 0.8, p90 0.8), Node 4.7 ms; release build, run as hd FILE.cwasm |
| runtime | map: hd / Node | 0.75x | ≤ 3.00x | PASS | hd 4.2 ms (p10 4.2, p90 4.2), Node 5.7 ms; release build, run as hd FILE.cwasm |
| runtime | sort: hd / Node | 0.23x | ≤ 3.00x | PASS | hd 3.8 ms (p10 3.8, p90 3.8), Node 16 ms; release build, run as hd FILE.cwasm |
| allocations | counted loop, bytes per iteration | 0.00 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | list loop, bytes per iteration | - | 0 allocations (&lt; 1 B/iter) | FAIL | hd build --release --engine node (alloc-1-small) exited 101: error: src/main.hd:7:18: use-of-moved-value: `items` was moved before this use; its type `List[i64]` is declared `impl !Copy`, so it is not copied &#124;     fix: clone `items` where it moves |
| allocations | map loop, bytes per iteration | - | 0 allocations (&lt; 1 B/iter) | FAIL | hd build --release --engine node (alloc-2-small) exited 101: error: src/main.hd:7:29: use-of-moved-value: `table` was moved before this use; its type `Map[string, i64]` is declared `impl !Copy`, so it is not copied &#124;     fix: clone `table` where it moves |
| allocations | iterator chain, bytes per iteration | 0.00 B/iter | ≤ 1 allocation (≤ 32 B/iter) | PASS | release build, run as hd FILE.wasm |
| size-startup-heap | tiny program, release Wasm size | 49000 B | ≤ 2048 B | FAIL | benchmarks: fib 49122 B, sum 48912 B, string-build 50583 B, map 52891 B, sort 55212 B |
| size-startup-heap | tiny program, start to first output | 3.0 ms | ≤ 5.0 ms | PASS | release build, run as hd FILE.cwasm |
| size-startup-heap | peak heap, map: hd / Node | 0.51x | ≤ 2.00x | PASS | hd +7.0 MB, Node +13.8 MB over an empty program |
| size-startup-heap | peak heap, string-build: hd / Node | 0.12x | ≤ 2.00x | PASS | hd +2.3 MB, Node +19.9 MB over an empty program |
| host-call-overhead | Console println, per call | 1.2 µs | ≤ 1.0 µs | FAIL | 100000 calls; release build, run as hd FILE.cwasm |
| host-call-overhead | Fs read_text!, per call | 2.9 µs | ≤ 10 µs | PASS | 10000 calls; release build, run as hd FILE.cwasm |
| host-call-overhead | serde boundary (list_dir!), per call | 7.0 µs | ≤ 5.0 µs | FAIL | 10000 calls; release build, run as hd FILE.cwasm |
| suspension-overhead | await of a ready value, per await | 0.00 ns | ≤ 100 ns | PASS | 0.00 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | all! of two ready tasks, throughput | 20.0M/s | ≥ 1.0M/s | PASS | 100 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | race! of two ready tasks, throughput | 10.3M/s | ≥ 1.0M/s | PASS | 195 ns per iteration; release build, run as hd FILE.cwasm |
| serde-throughput | JSON encode, hd / Node MB/s | - | ≥ 0.50x | FAIL | hd build --release (serde-throughput-encode-small) exited 101: error: src/main.hd:11:32: use-of-moved-value: `docs` was moved before this use; its type `List[Order]` is declared `impl !Copy`, so it is not copied |
| serde-throughput | JSON decode, hd / Node MB/s | 0.12x | ≥ 0.50x | FAIL | median of 7 interleaved paired ratios; hd 34 MB/s (45488 B document), Node 276 MB/s; HD work 424 ms over 330 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | string build, hd / Node MB/s | 6.29x | ≥ 0.50x | PASS | median of 7 interleaved paired ratios; hd 1306 MB/s (1088890 B document), Node 206 MB/s; HD work 501 ms over 630 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | split, hd / Node MB/s | 1.65x | ≥ 0.50x | PASS | median of 7 interleaved paired ratios; hd 781 MB/s (1088890 B document), Node 473 MB/s; HD work 452 ms over 340 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | regex find_all, hd / Node MB/s | 0.43x | ≥ 0.50x | FAIL | median of 7 interleaved paired ratios; hd 62 MB/s (1088890 B document), Node 144 MB/s; HD work 588 ms over 35 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| dead-code | Wasm bytes per 1,000 lines | 7919 B | ≤ 10240 B | PASS | 57847 B at 1075 lines, 129123 B at 10076 lines; release build, run as hd FILE.wasm |
| dead-code | no unused std in the program | none | none | PASS | 48211 B either way; checked sizes, and import and export names |
| long-run-memory | RSS growth after warm-up, 1 min | 0.0 MB | ≤ 10.0 MB | PASS | 17518000 requests; RSS 25.6 MB after warm-up, 25.6 MB at the end; release build, run as hd FILE.cwasm |

## Correctness gate

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| conformance | pass rate, known failures excluded | 94.7% | ≥ 100.0% | FAIL | 9915 of 10469 unlisted cases passed |
| conformance | listed known failures | 164 | ≤ 0 | FAIL | KNOWN_FAILURES.tsv |
| incremental-soundness | incremental equals clean, after each edit | 100.0% | ≥ 100.0% | PASS | 20 of 20 runs matched over 16 edits |

## Recent runs

- [2026-12-13T04](daily/2026-12-13T04.json)
- [2026-12-12T13](daily/2026-12-12T13.json)
- [2026-12-12T05](daily/2026-12-12T05.json)
- [2026-12-11T13](daily/2026-12-11T13.json)
- [2026-12-11T06](daily/2026-12-11T06.json)
- [2026-12-10T12](daily/2026-12-10T12.json)
- [2026-12-10T03](daily/2026-12-10T03.json)
- [2026-12-09T08](daily/2026-12-09T08.json)
- [2026-12-08T23](daily/2026-12-08T23.json)
- [2026-12-08T09](daily/2026-12-08T09.json)
- [2026-12-08T02](daily/2026-12-08T02.json)
- [2026-12-07T05](daily/2026-12-07T05.json)
- [2026-12-06T20](daily/2026-12-06T20.json)
- [2026-12-06T04](daily/2026-12-06T04.json)
- [2026-12-05T20](daily/2026-12-05T20.json)
- [2026-12-05T05](daily/2026-12-05T05.json)
- [2026-12-04T21](daily/2026-12-04T21.json)
- [2026-12-04T12](daily/2026-12-04T12.json)
- [2026-12-03T23](daily/2026-12-03T23.json)
- [2026-12-03T15](daily/2026-12-03T15.json)
- [2026-12-03T05](daily/2026-12-03T05.json)
- [2026-12-02T19](daily/2026-12-02T19.json)
- [2026-12-02T10](daily/2026-12-02T10.json)
- [2026-12-01T13](daily/2026-12-01T13.json)
- [2026-12-01T02](daily/2026-12-01T02.json)
- [2026-11-30T05](daily/2026-11-30T05.json)
- [2026-11-29T20](daily/2026-11-29T20.json)
- [2026-11-29T04](daily/2026-11-29T04.json)
