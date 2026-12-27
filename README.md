# Daily goal metrics

Finished: 2026-12-27T18:14:00.253Z. Commit: c13cabcd55df9b73f310070a963af0cae005dd60.
Machine: ubuntu-latest, 4 CPUs (AMD EPYC 9V74 80-Core Processor).
Compiler: target/dist/hd.

502 passed, 23 failed, 19 n/a.

Timing movements of 10% or less are flagged as noise, not regressions.

## Changed since the previous run

- edit-latency: p50 check after a body edit: pass 42 ms → fail 55 ms
- edit-latency: p95 check after a body edit: pass 44 ms → pass 147 ms
- edit-latency: p50 check after a signature edit: pass 49 ms → fail 61 ms
- edit-latency: p95 check after a signature edit: pass 52 ms → pass 65 ms
- cold-check: median cold check, 10k lines: fail 2880 ms → fail 3419 ms
- build-latency: num-hd dev cold: pass 4518 ms → pass 5440 ms
- build-latency: num-hd dev edit: pass 272 ms → pass 321 ms
- test-latency: median edit-then-test: pass 109 ms → pass 155 ms
- pathological: overlapping-from: time at 4x: pass 66 ms → pass 73 ms
- pathological: overlapping-from: peak RSS at 4x: pass 148.1 MB → pass 109.1 MB
- pathological: deep-blocks: time at 4x: pass 35 ms → pass 44 ms
- pathological: deep-blocks: peak RSS at 4x: pass 139.7 MB → pass 102.7 MB
- pathological: deep-parens: time at 4x: pass 35 ms → pass 40 ms
- pathological: deep-parens: peak RSS at 4x: pass 143.1 MB → pass 102.9 MB
- pathological: method-chain: time at 4x: pass 37 ms → pass 43 ms
- pathological: method-chain: peak RSS at 4x: pass 141.5 MB → pass 104.0 MB
- pathological: iterator-chain: time at 4x: pass 47 ms → pass 53 ms
- pathological: iterator-chain: peak RSS at 4x: pass 141.5 MB → pass 103.9 MB
- pathological: wide-list-literal: peak RSS at 4x: pass 157.7 MB → pass 121.9 MB
- pathological: large-enum-match: peak RSS at 4x: pass 143.6 MB → pass 105.3 MB
- pathological: deep-generic: time at 4x: pass 36 ms → pass 40 ms
- pathological: deep-generic: peak RSS at 4x: pass 141.1 MB → pass 103.5 MB
- pathological: question-chain: time at 4x: pass 43 ms → pass 50 ms
- pathological: question-chain: peak RSS at 4x: pass 143.0 MB → pass 105.2 MB
- pathological: big-file: time at 4x: pass 175 ms → pass 228 ms
- pathological: big-file: peak RSS at 4x: pass 186.9 MB → pass 157.0 MB
- scale: struct-chain-values build: pass 6.59x → pass 4.02x
- scale: use-names check: pass 4.63x → pass 4.00x
- scale: wide-struct build: pass 4.66x → pass 4.04x
- scale: generic-nest build: pass 4.28x → pass 3.81x
- scale: paren-nest build: pass 4.08x → pass 4.54x
- fmt: hd fmt, 10k lines: pass 37 ms → pass 41 ms
- dev-speed: geomean dev / optimized: pass 2.41x → pass 2.06x
- long-session: RSS growth, REPL inputs 100 to 1000: pass 6.1 MB → n/a -
- startup: hd --version: CPU time: pass 1.0 ms → pass 1.5 ms
- startup: hd --version: peak RSS: pass 9.4 MB → pass 7.3 MB
- startup: hd check empty.hd, just written: wall time: pass 16 ms → pass 13 ms
- startup: hd check empty.hd, just written: CPU time: pass 15 ms → pass 13 ms
- startup: hd check empty.hd, just written: peak RSS: fail 82.2 MB → fail 61.0 MB
- startup: hd check empty.hd, settled: peak RSS: fail 82.0 MB → fail 59.9 MB
- concurrency: same edits, p95 latency at N = 16 vs N = 1: pass 5.10x → fail 6.72x
- disk: artifacts per worktree: pass 17968 B → pass 15148 B
- disk: toolchain, once per machine: pass 91.3 MB → pass 79.6 MB
- proptest-perf: property cases per second: pass 111k/s → pass 130k/s
- proptest-perf: time to shrink a known failure: pass 4.0 ms → pass 3.0 ms
- unit-test-perf: 1,000 unit tests, warm: pass 46 ms → pass 57 ms
- unit-test-perf: overhead per unit test: pass 24 µs → pass 34 µs
- integration-test-perf: setup per integration test program: pass 1.2 ms → pass 1.6 ms
- integration-test-perf: cost per doc test: pass 3.1 ms → pass 4.0 ms
- runtime: string-build: Wasmtime / go: fail 1.78x → pass 1.42x
- runtime: string-build: Wasmtime / rust: fail 5.33x → fail 4.25x
- size-startup-heap: tiny program, start to first output: fail 13 ms → fail 11 ms
- size-startup-heap: peak RSS above baseline, map: hd / Node: pass 0.48x → pass 0.01x
- size-startup-heap: peak RSS above baseline, string-build: hd / Node: pass 0.19x → n/a noise
- host-call-overhead: Console println, per call: fail 1.1 µs → fail 3.2 µs
- host-call-overhead: Fs read_text!, per call: pass 3.1 µs → pass 8.9 µs
- host-call-overhead: serde boundary (list_dir!), per call: fail 7.2 µs → fail 16 µs
- suspension-overhead: all! of two ready tasks, throughput: pass 23.5M/s → pass 16.7M/s
- suspension-overhead: race! of two ready tasks, throughput: pass 14.3M/s → pass 10.5M/s
- text-throughput: split, hd / Node MB/s: pass 2.04x → pass 1.54x
- text-throughput: regex find_all, hd / Node MB/s: pass 1.13x → pass 0.99x
- long-run-memory: RSS growth after warm-up, 10 min: pass 0.0 MB → n/a -
- conformance: CLI pass rate, known failures excluded: pass 100.0% → n/a unknown

## Pillar 1

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| edit-latency | p50 check after a body edit | 55 ms | ≤ 50 ms | FAIL | body edits in order (ms): 58, 52, 52, 56, 52, 77, 137, 111, 147, 53, 54, 55, 168, 52, 52, 54, 54, 58, 56, 55 |
| edit-latency | p95 check after a body edit | 147 ms | ≤ 200 ms | PASS | body edits in order (ms): 58, 52, 52, 56, 52, 77, 137, 111, 147, 53, 54, 55, 168, 52, 52, 54, 54, 58, 56, 55 |
| edit-latency | p50 check after a signature edit | 61 ms | ≤ 50 ms | FAIL | signature edits in order (ms): 61, 63, 61, 60, 62, 65, 60, 109, 61, 58, 62, 58, 64, 59, 64, 64, 60, 58, 59, 61 |
| edit-latency | p95 check after a signature edit | 65 ms | ≤ 200 ms | PASS | signature edits in order (ms): 61, 63, 61, 60, 62, 65, 60, 109, 61, 58, 62, 58, 64, 59, 64, 64, 60, 58, 59, 61 |
| cold-check | median cold check, 10k lines | 3419 ms | ≤ 1000 ms | FAIL |  |
| build-latency | num-hd dev cold | 5440 ms | successful completion | PASS | bench executable, two workers, wall time |
| build-latency | num-hd dev warm | 22 ms | successful completion | PASS | bench executable, two workers, wall time Timing change ≤10%: noise. |
| build-latency | num-hd dev edit | 321 ms | successful completion | PASS | bench executable, two workers, wall time |
| test-latency | median edit-then-test | 155 ms | ≤ 300 ms | PASS |  |
| test-latency | num-hd dev cold | - | successful completion | FAIL | num-hd dev cold exited 101: error: fft/tests/axes.hd:45:16: ambiguous-type: a type argument has several instantiations through its bound; write it explicitly &#124; error: fft/tests/axes.hd:46:16: ambiguous-type: a type argument has several instantiations through its bound; write it explicitly |
| mistakes | programs with exactly one diagnostic | 100.0% | ≥ 95.0% | PASS | 67 of 67 |
| mistakes | one diagnostic with the expected code | 100.0% | ≥ 95.0% | PASS | 67 of 67 |
| mistakes | fix-it makes hd check pass | 53.7% | ≥ 80.0% | FAIL | 36 of 67 resolved; offer coverage 53.7% (36), first repair success 100.0% |
| mistakes | largest diagnostic text | 293 B | ≤ 240 B | FAIL | p50 141 B, p95 263 B, 3.55 first repairs/kB across 67 responses |
| mistakes | largest diagnostic JSON per program | 765 B | ≤ 240 B | FAIL | p50 303 B, p95 705 B, 1.63 first repairs/kB across 67 responses |
| answer-size | hd doc of a data type | 125 B | ≤ 1000 B | PASS |  |
| answer-size | hd doc of a payload enum | 167 B | ≤ 1000 B | PASS |  |
| answer-size | one failing hd test, text | 319 B | ≤ 800 B | PASS |  |
| answer-size | one failing test, JSON object | 139 B | ≤ 400 B | PASS |  |
| answer-size | one diagnostic, JSON object | 159 B | ≤ 600 B | PASS |  |
| determinism | inputs with byte-identical output | 8 of 8 | all identical | PASS |  |
| pathological | overlapping-from: time at 4x | 73 ms | ≤ 2000 ms | PASS |  |
| pathological | overlapping-from: peak RSS at 4x | 109.1 MB | ≤ 200.0 MB | PASS |  |
| pathological | overlapping-from: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 60.0 → 73.0 ms, start-up 42.0 ms |
| pathological | deep-blocks: time at 4x | 44 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-blocks: peak RSS at 4x | 102.7 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-blocks: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 40.0 → 44.0 ms, start-up 42.0 ms |
| pathological | deep-parens: time at 4x | 40 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-parens: peak RSS at 4x | 102.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-parens: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 40.0 → 40.0 ms, start-up 42.0 ms |
| pathological | method-chain: time at 4x | 43 ms | ≤ 2000 ms | PASS |  |
| pathological | method-chain: peak RSS at 4x | 104.0 MB | ≤ 200.0 MB | PASS |  |
| pathological | method-chain: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 44.0 → 43.0 ms, start-up 42.0 ms |
| pathological | iterator-chain: time at 4x | 53 ms | ≤ 2000 ms | PASS |  |
| pathological | iterator-chain: peak RSS at 4x | 103.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | iterator-chain: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 46.0 → 53.0 ms, start-up 42.0 ms |
| pathological | wide-list-literal: time at 4x | 86 ms | ≤ 2000 ms | PASS |  |
| pathological | wide-list-literal: peak RSS at 4x | 121.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | wide-list-literal: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 65.0 → 86.0 ms, start-up 42.0 ms |
| pathological | large-enum-match: time at 4x | 47 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | large-enum-match: peak RSS at 4x | 105.3 MB | ≤ 200.0 MB | PASS |  |
| pathological | large-enum-match: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 48.0 → 47.0 ms, start-up 42.0 ms |
| pathological | deep-generic: time at 4x | 40 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-generic: peak RSS at 4x | 103.5 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-generic: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 45.0 → 40.0 ms, start-up 42.0 ms |
| pathological | question-chain: time at 4x | 50 ms | ≤ 2000 ms | PASS |  |
| pathological | question-chain: peak RSS at 4x | 105.2 MB | ≤ 200.0 MB | PASS |  |
| pathological | question-chain: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 45.0 → 50.0 ms, start-up 42.0 ms |
| pathological | big-file: time at 4x | 228 ms | ≤ 2000 ms | PASS |  |
| pathological | big-file: peak RSS at 4x | 157.0 MB | ≤ 200.0 MB | PASS |  |
| pathological | big-file: growth exponent | 1.03 | ≤ 1.30 | PASS | 2x→4x; 133.0 → 228.0 ms, start-up 42.0 ms |
| scale | fn-items check | 4.08x | ≤ 5x | PASS | stage_fuel 259256306 → 1058007575 (4.08x, limit 5.00x) |
| scale | fn-items fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | fn-items build | 4.17x | ≤ 5x | PASS | hashes 75762 → 315690 (4.17x, limit 5.00x) |
| scale | bang-chain check | 4.06x | ≤ 5x | PASS | stage_fuel 259566894 → 1054058892 (4.06x, limit 5.00x) |
| scale | bang-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | bang-chain build | 4.15x | ≤ 5x | PASS | hashes 87716 → 363917 (4.15x, limit 5.00x) |
| scale | struct-items check | 4.08x | ≤ 5x | PASS | stage_fuel 208115780 → 849995321 (4.08x, limit 5.00x) |
| scale | struct-items fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | struct-items build | 4.19x | ≤ 5x | PASS | hashes 45367 → 190170 (4.19x, limit 5.00x) |
| scale | enum-items check | 4.10x | ≤ 5x | PASS | stage_fuel 663885815 → 2724415575 (4.10x, limit 5.00x) |
| scale | enum-items fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | enum-items build | 4.07x | ≤ 5x | PASS | hashes 161917 → 659232 (4.07x, limit 5.00x) |
| scale | trait-items check | 4.06x | ≤ 5x | PASS | stage_fuel 831904290 → 3379961509 (4.06x, limit 5.00x) |
| scale | trait-items fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | trait-items build | 4.08x | ≤ 5x | PASS | stage_fuel 2543767135 → 10383182044 (4.08x, limit 5.00x) |
| scale | impl-methods check | 4.10x | ≤ 5x | PASS | stage_fuel 307972527 → 1263349466 (4.10x, limit 5.00x) |
| scale | impl-methods fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | impl-methods build | 4.12x | ≤ 5x | PASS | hashes 98832 → 407511 (4.12x, limit 5.00x) |
| scale | traits-of-one-struct check | 4.05x | ≤ 5x | PASS | stage_fuel 608794463 → 2465419966 (4.05x, limit 5.00x) |
| scale | traits-of-one-struct fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | traits-of-one-struct build | 4.10x | ≤ 5x | PASS | stage_fuel 1968084495 → 8069264736 (4.10x, limit 5.00x) |
| scale | impls-of-one-trait check | 4.08x | ≤ 5x | PASS | stage_fuel 592338023 → 2415268337 (4.08x, limit 5.00x) |
| scale | impls-of-one-trait fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | impls-of-one-trait build | 4.04x | ≤ 5x | PASS | stage_fuel 2873745897 → 11606983192 (4.04x, limit 5.00x) |
| scale | operator-impls check | 4.07x | ≤ 5x | PASS | stage_fuel 760786844 → 3096302241 (4.07x, limit 5.00x) |
| scale | operator-impls fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | operator-impls build | 4.05x | ≤ 5x | PASS | stage_fuel 2300945516 → 9311550383 (4.05x, limit 5.00x) |
| scale | derive-items check | 4.00x | ≤ 5x | PASS | stage_bodies 1750 → 7000 (4.00x, limit 5.00x) |
| scale | derive-items fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | derive-items build | 4.00x | ≤ 5x | PASS | stage_bodies 1750 → 7000 (4.00x, limit 5.00x) |
| scale | dyn-values check | 4.07x | ≤ 5x | PASS | stage_fuel 712254310 → 2898305496 (4.07x, limit 5.00x) |
| scale | dyn-values fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | dyn-values build | 4.04x | ≤ 5x | PASS | stage_fuel 4958982727 → 20025008415 (4.04x, limit 5.00x) |
| scale | consts check | 4.01x | ≤ 5x | PASS | stage_copied_bytes 275185 → 1103373 (4.01x, limit 5.00x) |
| scale | consts fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | consts build | 4.20x | ≤ 5x | PASS | hashes 36255 → 152257 (4.20x, limit 5.00x) |
| scale | local-items check | 4.08x | ≤ 5x | PASS | stage_fuel 626860504 → 2555995324 (4.08x, limit 5.00x) |
| scale | local-items fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | local-items build | 4.02x | ≤ 5x | PASS | stage_fuel 2625001963 → 10557753870 (4.02x, limit 5.00x) |
| scale | syntax-items check | 4.00x | ≤ 5x | PASS | stage_bodies 2601 → 10401 (4.00x, limit 5.00x) |
| scale | syntax-items fmt | 3.99x | ≤ 10x | PASS | alloc_bytes 643816 → 2569816 (3.99x, limit 10.00x) |
| scale | syntax-items build | 4.00x | ≤ 5x | PASS | stage_bodies 2601 → 10401 (4.00x, limit 5.00x) |
| scale | struct-chain check | 4.02x | ≤ 5x | PASS | stage_fuel 118400071 → 475499206 (4.02x, limit 5.00x) |
| scale | struct-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | struct-chain-values check | 4.07x | ≤ 5x | PASS | stage_fuel 139569961 → 568639297 (4.07x, limit 5.00x) |
| scale | struct-chain-values fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | struct-chain-values build | 4.02x | ≤ 5x | PASS | stage_copies 2678 → 10778 (4.02x, limit 5.00x) |
| scale | modules check | 4.15x | ≤ 5x | PASS | hashes 14892 → 61854 (4.15x, limit 5.00x) |
| scale | modules fmt | 4.00x | ≤ 5x | PASS | allocs 21498 → 86002 (4.00x, limit 5.00x) |
| scale | modules build | 4.11x | ≤ 5x | PASS | hashes 138853 → 570996 (4.11x, limit 5.00x) |
| scale | use-names check | 4.00x | ≤ 5x | PASS | stage_copied_bytes 931195 → 3729067 (4.00x, limit 5.00x) |
| scale | use-names fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | use-names build | 4.16x | ≤ 5x | PASS | hashes 78700 → 327443 (4.16x, limit 5.00x) |
| scale | generic-fns check | 4.09x | ≤ 5x | PASS | stage_fuel 397626145 → 1626592265 (4.09x, limit 5.00x) |
| scale | generic-fns fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-fns build | 4.11x | ≤ 5x | PASS | hashes 144028 → 592278 (4.11x, limit 5.00x) |
| scale | generic-params check | 4.00x | ≤ 5x | PASS | lexed_bytes 1800 → 7200 (4.00x, limit 5.00x) |
| scale | generic-params fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-params build | 4.00x | ≤ 5x | PASS | lexed_bytes 1800 → 7200 (4.00x, limit 5.00x) |
| scale | param-bounds check | 4.18x | ≤ 5x | PASS | stage_fuel 52512010 → 219276884 (4.18x, limit 5.00x) |
| scale | param-bounds fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | param-bounds build | 4.60x | ≤ 5x | PASS | hashes 1541 → 7085 (4.60x, limit 5.00x) |
| scale | type-defaults check | 4.05x | ≤ 5x | PASS | stage_fuel 1001722207 → 4056879909 (4.05x, limit 5.00x) |
| scale | type-defaults fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | type-defaults build | 4.05x | ≤ 5x | PASS | stage_fuel 2805415714 → 11352578195 (4.05x, limit 5.00x) |
| scale | alias-chain check | 9.12x | ≤ 5x | PASS | accepted superlinear, types.limit.type-size: stage_fuel 167114847 → 1523449046 (9.12x, limit 5.00x) |
| scale | alias-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | alias-chain build | 8.09x | ≤ 5x | PASS | accepted superlinear, types.limit.type-size: stage_fuel 211405455 → 1709317600 (8.09x, limit 5.00x) |
| scale | row-chain check | 4.12x | ≤ 5x | PASS | stage_fuel 307583141 → 1268085779 (4.12x, limit 5.00x) |
| scale | row-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | row-chain build | 4.11x | ≤ 5x | PASS | hashes 122217 → 501849 (4.11x, limit 5.00x) |
| scale | row-traits check | 4.06x | ≤ 5x | PASS | stage_copied_bytes 118713 → 482007 (4.06x, limit 5.00x) |
| scale | row-traits fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | row-traits build | 4.49x | ≤ 5x | PASS | hashes 1339 → 6006 (4.49x, limit 5.00x) |
| scale | closures check | 4.03x | ≤ 5x | PASS | stage_copied_bytes 446340 → 1798780 (4.03x, limit 5.00x) |
| scale | closures fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | closures build | 4.11x | ≤ 5x | PASS | hashes 47402 → 194825 (4.11x, limit 5.00x) |
| scale | generic-local-fns check | 4.10x | ≤ 5x | PASS | stage_fuel 316435141 → 1297161942 (4.10x, limit 5.00x) |
| scale | generic-local-fns fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-local-fns build | 4.07x | ≤ 5x | PASS | hashes 164153 → 667898 (4.07x, limit 5.00x) |
| scale | let-statements check | 4.05x | ≤ 5x | PASS | stage_fuel 72112162 → 292051293 (4.05x, limit 5.00x) |
| scale | let-statements fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | let-statements build | 4.56x | ≤ 5x | PASS | hashes 7230 → 32954 (4.56x, limit 5.00x) |
| scale | matches check | 4.05x | ≤ 5x | PASS | stage_fuel 243995333 → 988063896 (4.05x, limit 5.00x) |
| scale | matches fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | matches build | 4.03x | ≤ 5x | PASS | stage_fuel 1032561647 → 4165354815 (4.03x, limit 5.00x) |
| scale | enum-arms check | 4.02x | ≤ 5x | PASS | stage_copied_bytes 336895 → 1353711 (4.02x, limit 5.00x) |
| scale | enum-arms fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | enum-arms build | 4.05x | ≤ 5x | PASS | stage_copied_bytes 3527692 → 14302221 (4.05x, limit 5.00x) |
| scale | tuple-patterns check | 4.02x | ≤ 5x | PASS | stage_fuel 149415934 → 600319248 (4.02x, limit 5.00x) |
| scale | tuple-patterns fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | tuple-patterns build | 4.24x | ≤ 5x | PASS | hashes 15247 → 64662 (4.24x, limit 5.00x) |
| scale | range-patterns check | 4.08x | ≤ 5x | PASS | stage_fuel 463037863 → 1891431099 (4.08x, limit 5.00x) |
| scale | range-patterns fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | range-patterns build | 4.14x | ≤ 5x | PASS | hashes 84877 → 351275 (4.14x, limit 5.00x) |
| scale | wide-struct check | 4.01x | ≤ 5x | PASS | stage_copied_bytes 306669 → 1230481 (4.01x, limit 5.00x) |
| scale | wide-struct fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | wide-struct build | 4.04x | ≤ 5x | PASS | stage_copied_bytes 2959995 → 11957780 (4.04x, limit 5.00x) |
| scale | call-args check | 4.12x | ≤ 5x | PASS | stage_copied_bytes 12404 → 51120 (4.12x, limit 5.00x) |
| scale | call-args fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | call-args build | 4.00x | ≤ 5x | PASS | lexed_bytes 400 → 1600 (4.00x, limit 5.00x) |
| scale | binary-chain check | 4.12x | ≤ 5x | PASS | stage_copied_bytes 40055 → 164931 (4.12x, limit 5.00x) |
| scale | binary-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | binary-chain build | 4.15x | ≤ 5x | PASS | stage_fuel 56873801 → 235798741 (4.15x, limit 5.00x) |
| scale | interpolation check | 4.10x | ≤ 5x | PASS | stage_copied_bytes 94685 → 387755 (4.10x, limit 5.00x) |
| scale | interpolation fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | interpolation build | 4.57x | ≤ 5x | PASS | stage_fuel 530141741 → 2420974851 (4.57x, limit 5.00x) |
| scale | list-literal check | 4.07x | ≤ 5x | PASS | stage_fuel 41397401 → 168602470 (4.07x, limit 5.00x) |
| scale | list-literal fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | list-literal build | 4.03x | ≤ 5x | PASS | stage_fuel 198098773 → 797804511 (4.03x, limit 5.00x) |
| scale | method-chain check | 4.13x | ≤ 5x | PASS | stage_fuel 22942497 → 94759605 (4.13x, limit 5.00x) |
| scale | method-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | method-chain build | 4.00x | ≤ 5x | PASS | lexed_bytes 8000 → 32000 (4.00x, limit 5.00x) |
| scale | pipe-chain check | 4.07x | ≤ 5x | PASS | stage_copied_bytes 38199 → 155575 (4.07x, limit 5.00x) |
| scale | pipe-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | pipe-chain build | 4.00x | ≤ 5x | PASS | lexed_bytes 3500 → 14000 (4.00x, limit 5.00x) |
| scale | question-chain check | 4.02x | ≤ 5x | PASS | stage_copied_bytes 196856 → 792168 (4.02x, limit 5.00x) |
| scale | question-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | question-chain build | 4.00x | ≤ 5x | PASS | lexed_bytes 8500 → 34000 (4.00x, limit 5.00x) |
| scale | if-nest check | 12.08x | ≤ 15.11x | PASS | lexed_bytes 1520 → 18368 (12.08x, limit 15.11x) |
| scale | if-nest fmt | - | ≤ 15.11x | PASS | no counter reached the floor |
| scale | if-nest build | 12.08x | ≤ 15.11x | PASS | lexed_bytes 1520 → 18368 (12.08x, limit 15.11x) |
| scale | block-nest check | 12.23x | ≤ 15.29x | PASS | lexed_bytes 2240 → 27392 (12.23x, limit 15.29x) |
| scale | block-nest fmt | - | ≤ 15.29x | PASS | no counter reached the floor |
| scale | block-nest build | 12.23x | ≤ 15.29x | PASS | lexed_bytes 2240 → 27392 (12.23x, limit 15.29x) |
| scale | for-nest check | 11.60x | ≤ 14.5x | PASS | lexed_bytes 1616 → 18752 (11.60x, limit 14.50x) |
| scale | for-nest fmt | - | ≤ 14.5x | PASS | no counter reached the floor |
| scale | for-nest build | 11.60x | ≤ 14.5x | PASS | lexed_bytes 1616 → 18752 (11.60x, limit 14.50x) |
| scale | while-nest check | 12.08x | ≤ 15.11x | PASS | lexed_bytes 1520 → 18368 (12.08x, limit 15.11x) |
| scale | while-nest fmt | - | ≤ 15.11x | PASS | no counter reached the floor |
| scale | while-nest build | 12.08x | ≤ 15.11x | PASS | lexed_bytes 1520 → 18368 (12.08x, limit 15.11x) |
| scale | match-nest check | 12.83x | ≤ 16.03x | PASS | lexed_bytes 4176 → 53568 (12.83x, limit 16.03x) |
| scale | match-nest fmt | - | ≤ 16.03x | PASS | no counter reached the floor |
| scale | match-nest build | 12.83x | ≤ 16.03x | PASS | lexed_bytes 4176 → 53568 (12.83x, limit 16.03x) |
| scale | closure-nest check | 9.16x | ≤ 11.45x | PASS | lexed_bytes 930 → 8520 (9.16x, limit 11.45x) |
| scale | closure-nest fmt | - | ≤ 11.45x | PASS | no counter reached the floor |
| scale | closure-nest build | 9.16x | ≤ 11.45x | PASS | lexed_bytes 930 → 8520 (9.16x, limit 11.45x) |
| scale | option-nest check | 4.27x | ≤ 5x | PASS | stage_copied_bytes 4606 → 19646 (4.27x, limit 5.00x) |
| scale | option-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | option-nest build | 4.31x | ≤ 5x | PASS | hashes 583 → 2510 (4.31x, limit 5.00x) |
| scale | list-type-nest check | 4.11x | ≤ 5x | PASS | stage_copied_bytes 3796 → 15605 (4.11x, limit 5.00x) |
| scale | list-type-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | list-type-nest build | 4.51x | ≤ 5x | PASS | stage_copied_bytes 1015425 → 4579881 (4.51x, limit 5.00x) |
| scale | generic-nest check | 3.90x | ≤ 5x | PASS | stage_fuel 1178342 → 4592088 (3.90x, limit 5.00x) |
| scale | generic-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-nest build | 3.81x | ≤ 5x | PASS | hashes 1328 → 5061 (3.81x, limit 5.00x) |
| scale | paren-nest check | 4.00x | ≤ 5x | PASS | stage_copied_bytes 1752 → 7008 (4.00x, limit 5.00x) |
| scale | paren-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | paren-nest build | 4.54x | ≤ 5x | PASS | stage_fuel 1614817 → 7328262 (4.54x, limit 5.00x) |
| scale | arith-nest check | 4.23x | ≤ 5x | PASS | stage_copied_bytes 4272 → 18051 (4.23x, limit 5.00x) |
| scale | arith-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | arith-nest build | 4.13x | ≤ 5x | PASS | stage_copied_bytes 15487 → 64038 (4.13x, limit 5.00x) |
| scale | bool-nest check | 4.19x | ≤ 5x | PASS | stage_copied_bytes 3208 → 13431 (4.19x, limit 5.00x) |
| scale | bool-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | bool-nest build | 4.16x | ≤ 5x | PASS | stage_copied_bytes 9348 → 38862 (4.16x, limit 5.00x) |
| scale | bit-nest check | 4.29x | ≤ 5x | PASS | stage_copied_bytes 8692 → 37308 (4.29x, limit 5.00x) |
| scale | bit-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | bit-nest build | 4.19x | ≤ 5x | PASS | stage_copied_bytes 24320 → 101878 (4.19x, limit 5.00x) |
| scale | tuple-nest check | 4.18x | ≤ 5x | PASS | stage_copied_bytes 5092 → 21286 (4.18x, limit 5.00x) |
| scale | tuple-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | tuple-nest build | 4.29x | ≤ 5x | PASS | hashes 846 → 3631 (4.29x, limit 5.00x) |
| scale | tuple-nest-string check | 4.18x | ≤ 5x | PASS | stage_copied_bytes 5124 → 21408 (4.18x, limit 5.00x) |
| scale | tuple-nest-string fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | tuple-nest-string build | 4.00x | ≤ 5x | PASS | lexed_bytes 384 → 1536 (4.00x, limit 5.00x) |
| scale | if-expr-nest check | 4.05x | ≤ 5x | PASS | stage_copied_bytes 2921 → 11836 (4.05x, limit 5.00x) |
| scale | if-expr-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | if-expr-nest build | 4.18x | ≤ 5x | PASS | stage_fuel 2691689 → 11241653 (4.18x, limit 5.00x) |
| scale | call-nest check | 3.95x | ≤ 5x | PASS | stage_copied_bytes 1734 → 6852 (3.95x, limit 5.00x) |
| scale | call-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | call-nest build | 2.78x | ≤ 5x | PASS | stage_copied_bytes 10338 → 28754 (2.78x, limit 5.00x) |
| scale | index-nest check | 4.22x | ≤ 5x | PASS | stage_copied_bytes 2478 → 10447 (4.22x, limit 5.00x) |
| scale | index-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | index-nest build | 4.07x | ≤ 5x | PASS | stage_copied_bytes 17167 → 69831 (4.07x, limit 5.00x) |
| scale | fn-nest check | 10.74x | ≤ 13.42x | PASS | lexed_bytes 1824 → 19584 (10.74x, limit 13.42x) |
| scale | fn-nest fmt | - | ≤ 13.42x | PASS | no counter reached the floor |
| scale | fn-nest build | 10.74x | ≤ 13.42x | PASS | lexed_bytes 1824 → 19584 (10.74x, limit 13.42x) |
| scale | module-path-nest check | 11.49x | ≤ 14.36x | PASS | lexed_bytes 1231 → 14143 (11.49x, limit 14.36x) |
| scale | module-path-nest fmt | 10.11x | ≤ 28.72x | PASS | alloc_bytes 102691 → 1038437 (10.11x, limit 28.72x) |
| scale | module-path-nest build | 11.49x | ≤ 14.36x | PASS | lexed_bytes 1231 → 14143 (11.49x, limit 14.36x) |
| scale | nested-functions-with-a-row check | 11.66x | ≤ 14.57x | PASS | lexed_bytes 387 → 4512 (11.66x, limit 14.57x) |
| scale | nested-generic-functions check | 11.09x | ≤ 13.86x | PASS | lexed_bytes 540 → 5989 (11.09x, limit 13.86x) |
| scale | wide-functions-with-a-row check | 4.16x | ≤ 5.2x | PASS | lexed_bytes 9678 → 40278 (4.16x, limit 5.20x) |
| scale | ring-of-function-values check | 4.14x | ≤ 5.18x | PASS | lexed_bytes 7727 → 32028 (4.14x, limit 5.18x) |
| scale | omitted-results check | 4.12x | ≤ 5.15x | PASS | lexed_bytes 6488 → 26740 (4.12x, limit 5.15x) |
| scale | omitted-results-from-main check | 4.15x | ≤ 5.15x | PASS | stage_fuel 132229839 → 549388512 (4.15x, limit 5.15x) |
| scale | omitted-results-reading-a-binding check | 4.12x | ≤ 5.15x | PASS | lexed_bytes 6488 → 26740 (4.12x, limit 5.15x) |
| scale | omitted-results-in-a-cycle check | 4.12x | ≤ 5.15x | PASS | lexed_bytes 6484 → 26734 (4.12x, limit 5.15x) |
| scale | omitted-results-reading-a-later-binding check | 4.12x | ≤ 5.15x | PASS | lexed_bytes 6488 → 26740 (4.12x, limit 5.15x) |
| scale | omitted-results-naming-a-later-binding check | 4.12x | ≤ 5.15x | PASS | lexed_bytes 6488 → 26740 (4.12x, limit 5.15x) |
| scale | inferred-results-and-rows check | 4.35x | ≤ 5.43x | PASS | lexed_bytes 2242 → 9742 (4.35x, limit 5.43x) |
| scale | rows-in-a-ring check | 4.07x | ≤ 5.08x | PASS | lexed_bytes 14668 → 59668 (4.07x, limit 5.08x) |
| scale | rows-through-a-hub check | 4.06x | ≤ 5.07x | PASS | lexed_bytes 19380 → 78630 (4.06x, limit 5.07x) |
| scale | rows-in-a-call-cycle check | 4.15x | ≤ 5.19x | PASS | lexed_bytes 6942 → 28842 (4.15x, limit 5.19x) |
| scale | rows-in-a-wide-call-cycle check | 4.26x | ≤ 5.32x | PASS | lexed_bytes 34720 → 147820 (4.26x, limit 5.32x) |
| scale | rows-callee-first check | 4.15x | ≤ 5.19x | PASS | lexed_bytes 6942 → 28842 (4.15x, limit 5.19x) |
| scale | rows-callee-first-wide check | 4.21x | ≤ 5.26x | PASS | lexed_bytes 35224 → 148324 (4.21x, limit 5.26x) |
| scale | same-named-methods check | 4.14x | ≤ 5.05x | PASS | stage_fuel 422670954 → 1750407254 (4.14x, limit 5.05x) |
| scale | generic-aliases check | 5.19x | ≤ 5.54x | PASS | stage_fuel 9616846 → 49941519 (5.19x, limit 5.54x) |
| scale | generic-aliases-unmet check | 5.38x | ≤ 5.54x | PASS | stage_fuel 10423747 → 56037837 (5.38x, limit 5.54x) |
| scale | generic-aliases-of-a-type check | 5.03x | ≤ 5.54x | PASS | stage_fuel 10767614 → 54112974 (5.03x, limit 5.54x) |
| scale | aliases-past-the-depth check | 4.30x | ≤ 5.32x | PASS | stage_copied_bytes 7409365 → 31824374 (4.30x, limit 5.32x) |
| scale | public-aliases-past-the-depth check | 5.06x | ≤ 5.15x | PASS | stage_copied_bytes 1934480 → 9782480 (5.06x, limit 5.15x) |
| scale | chain-of-structs check | 4.20x | ≤ 5.25x | PASS | lexed_bytes 14228 → 59727 (4.20x, limit 5.25x) |
| scale | chain-of-generic-structs check | 4.12x | ≤ 5.11x | PASS | stage_fuel 203878661 → 840113340 (4.12x, limit 5.11x) |
| scale | users-of-a-growing-struct check | 4.28x | ≤ 5.35x | PASS | lexed_bytes 1556 → 6656 (4.28x, limit 5.35x) |
| scale | calls-on-a-growing-struct check | 4.09x | ≤ 5.12x | PASS | lexed_bytes 9988 → 40888 (4.09x, limit 5.12x) |
| scale | ring-of-growing-structs check | 4.24x | ≤ 5.3x | PASS | lexed_bytes 5562 → 23562 (4.24x, limit 5.30x) |
| scale | ring-of-structs check | 4.16x | ≤ 5.18x | PASS | stage_fuel 38990318 → 162200726 (4.16x, limit 5.18x) |
| scale | chain-of-moved-structs check | 4.31x | ≤ 5.38x | PASS | lexed_bytes 6880 → 29630 (4.31x, limit 5.38x) |
| scale | chain-of-moved-newtypes check | 4.34x | ≤ 5.43x | PASS | lexed_bytes 5776 → 25076 (4.34x, limit 5.43x) |
| scale | chain-into-a-ring-of-structs check | 4.15x | ≤ 5.18x | PASS | lexed_bytes 5530 → 22930 (4.15x, limit 5.18x) |
| scale | comb-of-struct-rings check | 4.15x | ≤ 5.19x | PASS | lexed_bytes 18266 → 75866 (4.15x, limit 5.19x) |
| scale | doubled-references check | 4.53x | ≤ 5.66x | PASS | lexed_bytes 374 → 1694 (4.53x, limit 5.66x) |
| scale | chain-of-list-types check | 4.61x | ≤ 5.62x | PASS | stage_copied_bytes 6439 → 29699 (4.61x, limit 5.62x) |
| scale | doubled-open-literals check | 4.53x | ≤ 5.66x | PASS | lexed_bytes 374 → 1694 (4.53x, limit 5.66x) |
| scale | doubled-tuple-in-a-generic-call check | 4.53x | ≤ 5.66x | PASS | lexed_bytes 374 → 1694 (4.53x, limit 5.66x) |
| scale | doubled-tuple-through-aliases check | 4.52x | ≤ 5.66x | PASS | lexed_bytes 749 → 3389 (4.52x, limit 5.66x) |
| scale | doubled-projection check | 4.37x | ≤ 5.42x | PASS | stage_fuel 6197559 → 27098977 (4.37x, limit 5.42x) |
| scale | doubled-parameter check | 4.33x | ≤ 5.42x | PASS | lexed_bytes 540 → 2340 (4.33x, limit 5.42x) |
| scale | doubled-struct-at-wire check | 4.46x | ≤ 5.57x | PASS | stage_copied_bytes 7231 → 32269 (4.46x, limit 5.57x) |
| scale | doubled-struct-at-a-marker check | 4.46x | ≤ 5.57x | PASS | stage_copied_bytes 7231 → 32269 (4.46x, limit 5.57x) |
| scale | nest-of-generic-calls check | 5.25x | ≤ 6.5x | PASS | stage_copied_bytes 865 → 4540 (5.25x, limit 6.50x) |
| scale | nest-of-a-parameter check | 5.38x | ≤ 6.5x | PASS | stage_fuel 777266 → 4181865 (5.38x, limit 6.50x) |
| scale | nest-of-nine-parameters check | 5.22x | ≤ 6.5x | PASS | stage_copied_bytes 3637 → 18995 (5.22x, limit 6.50x) |
| scale | aliases-that-do-not-copy check | 6.79x | ≤ 5.59x | PASS | known superlinear, #3384: stage_copied_bytes 28872 → 196154 (6.79x, limit 5.59x) |
| scale | variants-with-shared-data check | 4.26x | ≤ 5.32x | PASS | lexed_bytes 10744 → 45744 (4.26x, limit 5.32x) |
| scale | self-recursive-bounds check | 4.35x | ≤ 5.43x | PASS | lexed_bytes 568 → 2468 (4.35x, limit 5.43x) |
| scale | wide-local-headers check | 4.38x | ≤ 5.48x | PASS | lexed_bytes 1464 → 6414 (4.38x, limit 5.48x) |
| scale | nested-local-headers check | 9.92x | ≤ 12.4x | PASS | lexed_bytes 288 → 2858 (9.92x, limit 12.40x) |
| scale | wide-header-outlives check | 4.31x | ≤ 5.21x | PASS | stage_fuel 24406450 → 105141855 (4.31x, limit 5.21x) |
| scale | deep-header-outlives check | 6.02x | ≤ 7.5x | PASS | stage_fuel 1385811 → 8340255 (6.02x, limit 7.50x) |
| scale | marker-of-growing-enums check | 4.45x | ≤ 5.38x | PASS | stage_fuel 591513642 → 2634253781 (4.45x, limit 5.38x) |
| scale | marker-that-enums-lack check | 4.45x | ≤ 5.38x | PASS | stage_fuel 594897525 → 2649266470 (4.45x, limit 5.38x) |
| scale | derived-types check | 4.17x | ≤ 5.21x | PASS | lexed_bytes 23848 → 99448 (4.17x, limit 5.21x) |
| scale | local-types check | 4.10x | ≤ 5.08x | PASS | stage_fuel 349207992 → 1433001532 (4.10x, limit 5.08x) |
| scale | nested-ifs check | 12.72x | ≤ 15.89x | PASS | lexed_bytes 1816 → 23092 (12.72x, limit 15.89x) |
| scale | nested-matches check | 13.99x | ≤ 17.49x | PASS | lexed_bytes 1480 → 20710 (13.99x, limit 17.49x) |
| scale | nested-closures check | 11.47x | ≤ 14.33x | PASS | lexed_bytes 688 → 7888 (11.47x, limit 14.33x) |
| scale | nested-functions check | 10.64x | ≤ 13.3x | PASS | lexed_bytes 784 → 8344 (10.64x, limit 13.30x) |
| scale | nested-loops check | 12.50x | ≤ 15.63x | PASS | lexed_bytes 1864 → 23302 (12.50x, limit 15.63x) |
| scale | nested-parentheses check | 4.22x | ≤ 5.22x | PASS | stage_copied_bytes 3722 → 15717 (4.22x, limit 5.22x) |
| scale | long-sum check | 4.06x | ≤ 5.01x | PASS | stage_copied_bytes 85429 → 347181 (4.06x, limit 5.01x) |
| scale | long-list check | 4.11x | ≤ 5.01x | PASS | stage_fuel 52238692 → 214640706 (4.11x, limit 5.01x) |
| scale | many-statements check | 4.05x | ≤ 5.06x | PASS | stage_fuel 56671825 → 229374532 (4.05x, limit 5.06x) |
| scale | generic-calls check | 4.18x | ≤ 5.03x | PASS | stage_fuel 21577717 → 90232917 (4.18x, limit 5.03x) |
| scale | deferred-questions check | 4.09x | ≤ 5.03x | PASS | stage_fuel 53660190 → 219620034 (4.09x, limit 5.03x) |
| scale | literals-solved-later check | 4.13x | ≤ 5.16x | PASS | lexed_bytes 12472 → 51472 (4.13x, limit 5.16x) |
| scale | many-mutable-locals check | 4.14x | ≤ 5.17x | PASS | lexed_bytes 42404 → 175404 (4.14x, limit 5.17x) |
| scale | using-bindings check | 4.13x | ≤ 5.09x | PASS | stage_fuel 391654487 → 1618600024 (4.13x, limit 5.09x) |
| scale | function-values-used-widely check | 4.16x | ≤ 5.08x | PASS | stage_copied_bytes 32976 → 137036 (4.16x, limit 5.08x) |
| scale | function-values-used-deeply check | 6.88x | ≤ 24.23x | PASS | stage_copied_bytes 583 → 4011 (6.88x, limit 24.23x) |
| scale | chain-of-function-values check | 4.12x | ≤ 5.15x | PASS | lexed_bytes 10104 → 41607 (4.12x, limit 5.15x) |
| scale | closure-choices-of-4 check | 12.83x | ≤ 16.04x | PASS | lexed_bytes 240 → 3080 (12.83x, limit 16.04x) |
| scale | closure-choices-of-12 check | 12.83x | ≤ 16.04x | PASS | lexed_bytes 240 → 3080 (12.83x, limit 16.04x) |
| scale | pushes-to-top-level-lists check | 4.12x | ≤ 5.15x | PASS | lexed_bytes 24190 → 99690 (4.12x, limit 5.15x) |
| scale | chain-of-constants check | 4.33x | ≤ 5.41x | PASS | lexed_bytes 8254 → 35754 (4.33x, limit 5.41x) |
| scale | top-level-constants check | 4.24x | ≤ 5.3x | PASS | lexed_bytes 38155 → 161655 (4.24x, limit 5.30x) |
| scale | wide-const-inference check | 5.01x | ≤ 6.4x | PASS | stage_copied_bytes 1742 → 8734 (5.01x, limit 6.40x) |
| scale | deep-const-inference check | 6.63x | ≤ 8.15x | PASS | stage_fuel 1381159 → 9161424 (6.63x, limit 8.15x) |
| scale | const-inference-of-a-local-function check | 4.08x | ≤ 5.03x | PASS | stage_copied_bytes 57648 → 235024 (4.08x, limit 5.03x) |
| scale | const-inference-across-bodies check | 4.04x | ≤ 5.06x | PASS | lexed_bytes 15766 → 63766 (4.04x, limit 5.06x) |
| scale | prefix-operators check | 4.12x | ≤ 5.01x | PASS | stage_copied_bytes 34687 → 143063 (4.12x, limit 5.01x) |
| scale | joined-list check | 4.47x | ≤ 5.59x | PASS | lexed_bytes 2882 → 12882 (4.47x, limit 5.59x) |
| scale | newtype-constructors check | 4.10x | ≤ 5.12x | PASS | lexed_bytes 9302 → 38102 (4.10x, limit 5.12x) |
| scale | nested-newtype-constructors check | 6.03x | ≤ 7.5x | PASS | stage_copied_bytes 144206 → 868912 (6.03x, limit 7.50x) |
| scale | function-arguments-across-bodies check | 4.12x | ≤ 5.15x | PASS | lexed_bytes 5480 → 22580 (4.12x, limit 5.15x) |
| scale | function-arguments-nested check | 6.21x | ≤ 7.5x | PASS | stage_copied_bytes 1006 → 6245 (6.21x, limit 7.50x) |
| scale | calls-that-know-their-caller check | 4.04x | ≤ 5.01x | PASS | stage_copied_bytes 411689 → 1662689 (4.04x, limit 5.01x) |
| scale | small-functions check | 4.03x | ≤ 5.03x | PASS | stage_copied_bytes 311862 → 1255924 (4.03x, limit 5.03x) |
| scale | many-fields check | 4.17x | ≤ 5.21x | PASS | lexed_bytes 17218 → 71718 (4.17x, limit 5.21x) |
| scale | wide-values-compared check | 4.06x | ≤ 5.08x | PASS | lexed_bytes 18598 → 75598 (4.06x, limit 5.08x) |
| scale | match-of-an-enum check | 4.20x | ≤ 5.25x | PASS | lexed_bytes 14186 → 59553 (4.20x, limit 5.25x) |
| scale | wide-exhaustive-match check | 4.28x | ≤ 5.35x | PASS | lexed_bytes 14622 → 62622 (4.28x, limit 5.35x) |
| scale | deep-exhaustive-match check | 14.16x | ≤ 17.7x | PASS | lexed_bytes 33225 → 470431 (14.16x, limit 17.70x) |
| scale | match-of-tuples check | 4.21x | ≤ 5.26x | PASS | lexed_bytes 13236 → 55737 (4.21x, limit 5.26x) |
| scale | match-of-structs check | 4.15x | ≤ 5.19x | PASS | lexed_bytes 18714 → 77715 (4.15x, limit 5.19x) |
| scale | match-of-literals check | 4.20x | ≤ 5.25x | PASS | lexed_bytes 16863 → 70863 (4.20x, limit 5.25x) |
| scale | match-of-strings check | 4.17x | ≤ 5.22x | PASS | lexed_bytes 19857 → 82857 (4.17x, limit 5.22x) |
| scale | match-of-negative-floats check | 4.15x | ≤ 5.18x | PASS | lexed_bytes 9856 → 40857 (4.15x, limit 5.18x) |
| scale | match-with-guards check | 4.13x | ≤ 5.17x | PASS | lexed_bytes 10852 → 44853 (4.13x, limit 5.17x) |
| scale | match-of-literals-and-ranges check | 4.29x | ≤ 5.36x | PASS | lexed_bytes 10638 → 45639 (4.29x, limit 5.36x) |
| scale | nest-of-tuples check | 4.70x | ≤ 5.72x | PASS | stage_copied_bytes 4031 → 18961 (4.70x, limit 5.72x) |
| scale | nest-of-options check | 4.75x | ≤ 5.58x | PASS | stage_copied_bytes 3737 → 17768 (4.75x, limit 5.58x) |
| scale | nest-of-referenced-patterns check | 4.81x | ≤ 5.85x | PASS | stage_copied_bytes 9202 → 44247 (4.81x, limit 5.85x) |
| scale | match-of-two-arms-per-column check | 3.44x | ≤ 50.88x | PASS | lexed_bytes 914 → 3144 (3.44x, limit 50.88x) |
| scale | local-traits-of-one-method check | 4.21x | ≤ 5.15x | PASS | stage_fuel 209115236 → 879552652 (4.21x, limit 5.15x) |
| scale | bounded-traits-of-one-method check | 4.20x | ≤ 5.24x | PASS | lexed_bytes 36336 → 152436 (4.20x, limit 5.24x) |
| scale | inherent-members-of-one-name check | 4.11x | ≤ 5.05x | PASS | stage_fuel 329746349 → 1353805571 (4.11x, limit 5.05x) |
| scale | same-name-traits check | 4.20x | ≤ 5.25x | PASS | lexed_bytes 21292 → 89392 (4.20x, limit 5.25x) |
| scale | calls-of-one-trait check | 4.18x | ≤ 5.23x | PASS | lexed_bytes 10748 → 44948 (4.18x, limit 5.23x) |
| scale | calls-beside-a-blanket check | 4.18x | ≤ 5.23x | PASS | lexed_bytes 10748 → 44948 (4.18x, limit 5.23x) |
| scale | struct-of-many-traits check | 4.23x | ≤ 5.28x | PASS | lexed_bytes 11712 → 49512 (4.23x, limit 5.28x) |
| scale | bound-dispatch check | 4.08x | ≤ 5.08x | PASS | stage_fuel 272570587 → 1112842540 (4.08x, limit 5.08x) |
| scale | trait-value-dispatch check | 4.13x | ≤ 5.09x | PASS | stage_fuel 302519328 → 1249396835 (4.13x, limit 5.09x) |
| scale | nested-method-choice check | 4.90x | ≤ 5.94x | PASS | stage_copied_bytes 3334 → 16331 (4.90x, limit 5.94x) |
| scale | instance-per-argument check | 4.62x | ≤ 5.22x | PASS | stage_fuel 148302118 → 684524809 (4.62x, limit 5.22x) |
| scale | method-calls-through-bounds check | 4.27x | ≤ 5.34x | PASS | lexed_bytes 6142 → 26242 (4.27x, limit 5.34x) |
| scale | associated-calls-through-bounds check | 4.36x | ≤ 5.36x | PASS | stage_fuel 41997991 → 182921655 (4.36x, limit 5.36x) |
| scale | row-of-traits-reversed check | 4.24x | ≤ 5.3x | PASS | lexed_bytes 7220 → 30620 (4.24x, limit 5.30x) |
| scale | failing-calls-of-shared-traits check | 5.15x | ≤ 5.24x | PASS | stage_fuel 131482852 → 677274224 (5.15x, limit 5.24x) |
| scale | failing-calls-of-own-traits check | 5.22x | ≤ 5.27x | PASS | stage_fuel 122512042 → 639298828 (5.22x, limit 5.27x) |
| scale | opaque-results check | 4.54x | ≤ 5.68x | PASS | lexed_bytes 244 → 1108 (4.54x, limit 5.68x) |
| scale | supplied-requirements check | 4.20x | ≤ 5.08x | PASS | stage_copied_bytes 38259 → 160550 (4.20x, limit 5.08x) |
| scale | supplied-requirements-under-providers check | 6.17x | ≤ 7.71x | PASS | lexed_bytes 3156 → 19476 (6.17x, limit 7.71x) |
| scale | supplied-requirements-across-bodies check | 4.78x | ≤ 5.23x | PASS | stage_fuel 118880219 → 567816368 (4.78x, limit 5.23x) |
| scale | competing-scopes check | 4.12x | ≤ 5.15x | PASS | lexed_bytes 10862 → 44762 (4.12x, limit 5.15x) |
| scale | constrained-competing-scopes check | 4.16x | ≤ 5.15x | PASS | stage_copied_bytes 239912 → 997064 (4.16x, limit 5.15x) |
| scale | wide-outlives check | 4.36x | ≤ 5.2x | PASS | stage_fuel 77425597 → 337919027 (4.36x, limit 5.20x) |
| scale | deep-outlives check | 6.56x | ≤ 8.21x | PASS | lexed_bytes 234 → 1536 (6.56x, limit 8.21x) |
| scale | wide-outlives-with-constants check | 4.32x | ≤ 5.18x | PASS | stage_fuel 89487446 → 386508186 (4.32x, limit 5.18x) |
| scale | deep-outlives-with-constants check | 6.44x | ≤ 8.04x | PASS | lexed_bytes 303 → 1950 (6.44x, limit 8.04x) |
| scale | wide-outlives-by-head check | 4.62x | ≤ 5.21x | PASS | stage_fuel 81273989 → 375282575 (4.62x, limit 5.21x) |
| scale | deep-outlives-by-head check | 6.56x | ≤ 8.21x | PASS | lexed_bytes 234 → 1536 (6.56x, limit 8.21x) |
| scale | wide-outlives-by-argument check | 4.93x | ≤ 5.19x | PASS | stage_fuel 81685204 → 402536432 (4.93x, limit 5.19x) |
| scale | deep-outlives-by-argument check | 7.08x | ≤ 7.5x | PASS | stage_fuel 2500729 → 17706211 (7.08x, limit 7.50x) |
| scale | conversions-with-outlives check | 4.23x | ≤ 5.2x | PASS | stage_copied_bytes 34962 → 147750 (4.23x, limit 5.20x) |
| scale | conversions-with-deep-outlives check | 6.14x | ≤ 7.68x | PASS | lexed_bytes 234 → 1437 (6.14x, limit 7.68x) |
| scale | copies-that-close check | 4.40x | ≤ 5.26x | PASS | stage_fuel 8903541 → 39150842 (4.40x, limit 5.26x) |
| scale | copies-that-do-not-close check | 4.67x | ≤ 5.26x | PASS | stage_fuel 5435111 → 25392516 (4.67x, limit 5.26x) |
| scale | element-loans check | 4.21x | ≤ 5.26x | PASS | lexed_bytes 4394 → 18494 (4.21x, limit 5.26x) |
| scale | element-pushes check | 4.12x | ≤ 5.08x | PASS | stage_copied_bytes 59422 → 244727 (4.12x, limit 5.08x) |
| scale | reference-calls check | 4.17x | ≤ 5.08x | PASS | stage_copied_bytes 37806 → 157522 (4.17x, limit 5.08x) |
| scale | loans-of-one-local check | 4.09x | ≤ 5.11x | PASS | lexed_bytes 9956 → 40706 (4.09x, limit 5.11x) |
| scale | exclusive-loan-beside-patterns check | 4.79x | ≤ 5.85x | PASS | stage_copied_bytes 9246 → 44311 (4.79x, limit 5.85x) |
| scale | exclusive-loan-in-loops check | 4.82x | ≤ 6.03x | PASS | stage_copied_bytes 7874 → 37962 (4.82x, limit 6.03x) |
| scale | views-of-many-enums check | 4.07x | ≤ 5.09x | PASS | lexed_bytes 15628 → 63628 (4.07x, limit 5.09x) |
| scale | crossing-closures check | 4.17x | ≤ 5.21x | PASS | lexed_bytes 5868 → 24468 (4.17x, limit 5.21x) |
| scale | many-traits-from-modules check | 4.25x | ≤ 5.31x | PASS | lexed_bytes 8904 → 37854 (4.25x, limit 5.31x) |
| scale | modules-of-one-type check | 4.24x | ≤ 5.21x | PASS | stage_fuel 155803938 → 660490877 (4.24x, limit 5.21x) |
| scale | chain-of-modules check | 4.25x | ≤ 5.2x | PASS | stage_fuel 138209098 → 587851846 (4.25x, limit 5.20x) |
| scale | chain-of-modules-with-a-trait check | 4.25x | ≤ 5.18x | PASS | stage_fuel 160885014 → 683101686 (4.25x, limit 5.18x) |
| scale | chain-of-modules-with-one-trait check | 4.20x | ≤ 5.17x | PASS | stage_fuel 221385392 → 930644294 (4.20x, limit 5.17x) |
| scale | chain-of-modules-with-own-traits check | 4.89x | ≤ 5.22x | PASS | stage_fuel 297430668 → 1453562008 (4.89x, limit 5.22x) |
| scale | linted-derives-of-a-ring-of-modules lint | 5.16x | ≤ 5.24x | PASS | stage_fuel 940079105 → 4853955020 (5.16x, limit 5.24x) |
| scale | linted-bodies lint | 4.14x | ≤ 5.18x | PASS | lexed_bytes 16016 → 66316 (4.14x, limit 5.18x) |
| scale | nested-functions build | 11.66x | ≤ 14.57x | PASS | lexed_bytes 387 → 4512 (11.66x, limit 14.57x) |
| scale | wide-functions build | 4.45x | ≤ 5.26x | PASS | module_bytes 15214 → 67646 (4.45x, limit 5.26x) |
| scale | ring-of-function-values build | 4.21x | ≤ 5.24x | PASS | module_bytes 11998 → 50526 (4.21x, limit 5.24x) |
| scale | chain-of-omitted-results build | 4.33x | ≤ 5.42x | PASS | lexed_bytes 1186 → 5138 (4.33x, limit 5.42x) |
| scale | moves-and-borrows build | 4.27x | ≤ 5.34x | PASS | lexed_bytes 6142 → 26242 (4.27x, limit 5.34x) |
| scale | captures build | 4.27x | ≤ 5.14x | PASS | stage_fuel 143865549 → 614933920 (4.27x, limit 5.14x) |
| scale | captures-of-siblings build | 4.30x | ≤ 5.23x | PASS | module_bytes 13880 → 59622 (4.30x, limit 5.23x) |
| scale | inputs-of-a-function-value build | 5.82x | ≤ 6.89x | PASS | stage_fuel 3041779 → 17704053 (5.82x, limit 6.89x) |
| scale | copied-inputs-of-a-function-value build | 6.19x | ≤ 6.91x | PASS | stage_fuel 8964135 → 55448097 (6.19x, limit 6.91x) |
| scale | copies-of-inputs build | 6.93x | ≤ 7.87x | PASS | stage_fuel 6150757 → 42626233 (6.93x, limit 7.87x) |
| scale | waits-with-results build | 4.97x | ≤ 5.52x | PASS | stage_fuel 338859047 → 1684432292 (4.97x, limit 5.52x) |
| scale | waits-in-a-row build | 4.71x | ≤ 5.03x | PASS | stage_fuel 296566315 → 1397940074 (4.71x, limit 5.03x) |
| scale | waits-that-stay-live build | 4.64x | ≤ 5.4x | PASS | stage_fuel 158225293 → 733789800 (4.64x, limit 5.40x) |
| scale | waits-under-two-loops build | 4.45x | ≤ 5.12x | PASS | stage_fuel 521593531 → 2319293450 (4.45x, limit 5.12x) |
| scale | waits-under-twenty-loops build | 4.34x | ≤ 5.05x | PASS | stage_fuel 550170476 → 2389132661 (4.34x, limit 5.05x) |
| scale | loops-around-waits build | 1.06x | ≤ 1.25x | PASS | stage_fuel 3636995695 → 3857028605 (1.06x, limit 1.25x) |
| scale | loops-around-values build | 1.08x | ≤ 1.25x | PASS | stage_fuel 2245747494 → 2431813239 (1.08x, limit 1.25x) |
| scale | else-if-past-live-values build | 4.21x | ≤ 5.26x | PASS | lexed_bytes 33832 → 142332 (4.21x, limit 5.26x) |
| scale | live-strings build | 4.10x | ≤ 5.13x | PASS | stage_fuel 2674263843 → 10975174262 (4.10x, limit 5.13x) |
| scale | partial-drops build | 4.10x | ≤ 5.02x | PASS | stage_fuel 433387327 → 1777752235 (4.10x, limit 5.02x) |
| scale | if-values build | 4.16x | ≤ 5.03x | PASS | stage_fuel 151762296 → 631190561 (4.16x, limit 5.03x) |
| scale | ifs-of-and build | 4.10x | ≤ 5.03x | PASS | stage_fuel 171321883 → 703127270 (4.10x, limit 5.03x) |
| scale | ifs-of-or build | 4.10x | ≤ 5.03x | PASS | stage_fuel 171740766 → 704811552 (4.10x, limit 5.03x) |
| scale | ifs-of-not build | 4.10x | ≤ 5.03x | PASS | stage_fuel 184855980 → 757730715 (4.10x, limit 5.03x) |
| scale | whiles-of-and build | 4.07x | ≤ 5.03x | PASS | stage_fuel 234461408 → 953743562 (4.07x, limit 5.03x) |
| scale | if-elses-of-or build | 4.06x | ≤ 5.03x | PASS | stage_fuel 243724598 → 990661929 (4.06x, limit 5.03x) |
| scale | continues-of-and build | 4.06x | ≤ 5.03x | PASS | stage_fuel 311559116 → 1265828318 (4.06x, limit 5.03x) |
| scale | dispatch-on-literals build | 4.31x | ≤ 5.09x | PASS | module_bytes 316983 → 1367000 (4.31x, limit 5.09x) |
| scale | dispatch-on-strings build | 4.30x | ≤ 5.08x | PASS | module_bytes 132469 → 569281 (4.30x, limit 5.08x) |
| scale | matches-through-a-reference build | 4.06x | ≤ 5.07x | PASS | lexed_bytes 29442 → 119442 (4.06x, limit 5.07x) |
| scale | closures-in-a-closure build | 4.06x | ≤ 5.08x | PASS | stage_copied_bytes 1236440 → 5023433 (4.06x, limit 5.08x) |
| scale | closures-twenty-deep build | 4.06x | ≤ 5.04x | PASS | stage_copied_bytes 1276977 → 5178477 (4.06x, limit 5.04x) |
| scale | joins-of-comparisons build | 4.16x | ≤ 5.05x | PASS | stage_fuel 610887277 → 2538292509 (4.16x, limit 5.05x) |
| scale | deep-joins-of-comparisons build | 4.16x | ≤ 5.03x | PASS | stage_copied_bytes 9394114 → 39077106 (4.16x, limit 5.03x) |
| scale | depth-of-joins build | 6.15x | ≤ 7.64x | PASS | stage_copied_bytes 5254199 → 32297201 (6.15x, limit 7.64x) |
| scale | closures-with-strings build | 4.25x | ≤ 5.28x | PASS | stage_fuel 374350075 → 1592546919 (4.25x, limit 5.28x) |
| scale | chain-of-structs build | 4.32x | ≤ 5.4x | PASS | lexed_bytes 6447 → 27846 (4.32x, limit 5.40x) |
| scale | chain-of-counted-structs build | 4.29x | ≤ 5.36x | PASS | lexed_bytes 7743 → 33192 (4.29x, limit 5.36x) |
| scale | chain-of-counted-structs build --release | 4.83x | ≤ 5.36x | PASS | stage_copied_bytes 913022 → 4414338 (4.83x, limit 5.36x) |
| scale | chain-of-structs-by-value build | 4.39x | ≤ 5.36x | PASS | module_bytes 4057 → 17812 (4.39x, limit 5.36x) |
| scale | moved-fields build | 4.93x | ≤ 5.35x | PASS | stage_fuel 176367036 → 869672135 (4.93x, limit 5.35x) |
| scale | moved-fields-of-a-local build | 4.95x | ≤ 5.35x | PASS | stage_fuel 172269864 → 853226749 (4.95x, limit 5.35x) |
| scale | doubled-value build | 9.44x | ≤ 9.24x | PASS | stage_fuel 7909874 → 74660276 (9.44x, limit 9.24x) |
| scale | doubled-value-returned build | 9.41x | ≤ 9.2x | PASS | stage_fuel 8027030 → 75512570 (9.41x, limit 9.20x) |
| scale | doubled-value build --release | 16.69x | ≤ 9.24x | PASS | known superlinear, #3384: allocs 759 → 12666 (16.69x, limit 9.24x) |
| scale | list-of-a-doubled-byte build | 6.67x | ≤ 8.05x | PASS | allocs 904 → 6032 (6.67x, limit 8.05x) |
| scale | list-of-a-doubled-byte build --release | 8.73x | ≤ 8.05x | PASS | known superlinear, #3384: allocs 1121 → 9782 (8.73x, limit 8.05x) |
| scale | structs-of-lists build --release | 4.08x | ≤ 5.09x | PASS | lexed_bytes 90218 → 367718 (4.08x, limit 5.09x) |
| scale | cloned-structs-of-lists build | 4.20x | ≤ 5.25x | PASS | lexed_bytes 5670 → 23820 (4.20x, limit 5.25x) |
| scale | powers build | 4.02x | ≤ 5x | PASS | stage_copied_bytes 1345568 → 5415342 (4.02x, limit 5.00x) |
| scale | links-of-methods build | 4.02x | ≤ 5x | PASS | stage_copied_bytes 1101615 → 4431508 (4.02x, limit 5.00x) |
| scale | minus-signs build | 4.04x | ≤ 5x | PASS | stage_copied_bytes 478702 → 1933008 (4.04x, limit 5.00x) |
| scale | reads-of-references build | 4.03x | ≤ 5x | PASS | stage_copied_bytes 324799 → 1308203 (4.03x, limit 5.00x) |
| scale | staircase-match build | 10.04x | ≤ 12.55x | PASS | lexed_bytes 118 → 1185 (10.04x, limit 12.55x) |
| scale | widening-sites check | 6.34x | ≤ 7.5x | PASS | stage_copied_bytes 2197 → 13937 (6.34x, limit 7.50x) |
| scale | doubled-declarations check | 4.40x | ≤ 5.5x | PASS | lexed_bytes 1547 → 6808 (4.40x, limit 5.50x) |
| scale | aliases-top-first check | 4.48x | ≤ 5.27x | PASS | stage_copied_bytes 4376741 → 19609874 (4.48x, limit 5.27x) |
| scale | wrong-results check | 4.11x | ≤ 5.14x | PASS | lexed_bytes 123846 → 508846 (4.11x, limit 5.14x) |
| scale | unknown-names-in-a-local-function check | 4.06x | ≤ 5.07x | PASS | lexed_bytes 122692 → 497692 (4.06x, limit 5.07x) |
| scale | unknown-types-of-fields check | 4.09x | ≤ 5.11x | PASS | lexed_bytes 58296 → 238296 (4.09x, limit 5.11x) |
| scale | tested-modules test | 4.12x | ≤ 5.15x | PASS | lexed_bytes 38826 → 160026 (4.12x, limit 5.15x) |
| scale | test-of-a-chain-of-modules test | 4.21x | ≤ 5.26x | PASS | lexed_bytes 39704 → 167205 (4.21x, limit 5.26x) |
| scale | aliases-at-the-type-depth check | ok | as expected | PASS | n = 1000 |
| scale | aliases-past-the-type-depth check | ok | as expected | PASS | n = 1001 |
| scale | value-at-the-type-depth check | ok | as expected | PASS | n = 1000 |
| scale | value-past-the-type-depth check | ok | as expected | PASS | n = 1001 |
| scale | weakened-lists check | ok | as expected | PASS | n = 990 |
| scale | links-past-the-limit check | ok | as expected | PASS | n = 10001 |
| scale | prefixes-past-the-limit check | ok | as expected | PASS | n = 10001 |
| scale | powers-past-the-limit check | ok | as expected | PASS | n = 10001 |
| scale | generic-parameters-past-the-limit check | ok | as expected | PASS | n = 70000 |
| scale | global-past-the-value-size build | ok | as expected | PASS | n = 29 |
| scale | global-far-past-the-value-size build | ok | as expected | PASS | n = 130 |
| scale | nested-list-in-a-generic build | ok | as expected | PASS | n = 64 |
| scale | match-at-the-work-limit check | ok | as expected | PASS | n = 4194304 |
| scale | match-past-the-work-limit check | ok | as expected | PASS | n = 4194305 |
| scale | match-of-a-formula check | ok | as expected | PASS | n = 30 |
| scale | file-at-the-size-limit check | ok | as expected | PASS | n = 16777216 |
| scale | file-past-the-size-limit check | ok | as expected | PASS | n = 16777217 |
| scale | one-table build | ok | as expected | PASS | n = 65520 |
| scale | two-tables build | ok | as expected | PASS | n = 65521 |
| scale | table-of-an-enum build | ok | as expected | PASS | n = 65521 |
| scale | two-tables-of-an-enum build | ok | as expected | PASS | n = 65522 |
| scale | coverage: node kinds | 122/122 | 122/122 | PASS | exempt: Error |
| scale | coverage: node kinds repeated | 113/122 | reported | PASS | in no repeat shape: ReturnStmt, RangeExpr, LogicalOrExpr, LogicalAndExpr, BitwiseOrExpr, BitwiseXorExpr, BitwiseAndExpr, ShiftExpr, WhileExpr; exempt: Error |
| scale | coverage: node kinds nested | 59/122 | reported | PASS | in no nest shape: EnumDecl, TraitDecl, ImplDecl, TypeDecl, TestsBlock, Decorator, DefaultValue, ConstParameter, LifetimeParameter, BoundList, WhereClause, WhereBound, TypeDefault, ConstArgument, AssociatedTypeBinding, NamedArgument, EmbeddedField, EnumVariant, VariantSharedData, AssociatedTypeDecl, Derivation, DiscardStmt, BreakStmt, ContinueStmt, UsingStmt, ElseIfClause, MatchGuard, PipeExpr, RefExpr, DerefExpr, PowerExpr, TryExpr, SuspendExpr, PathExpr, TypeArgsExpr, TrailingCallExpr, PlaceholderExpr, MapExpr, MapEntry, SpreadExpr, ComprehensionExpr, ComprehensionFor, ComprehensionIf, ContextExpr, ContextEntry, Interpolation, LiteralPattern, NamedPattern, DataPattern, DataPatternField, SpreadPattern, RangePattern, DynType, ImplType, RefType, UnionType, ParenType, FunctionType, ProjectionType, ContextType, RestType, InferType, MarkerBound; exempt: Error |
| recheck-precision | modules rechecked, private body edit | 1 | ≤ 1 | PASS |  |
| recheck-precision | modules rechecked, public signature edit | 3 | ≤ 3 | PASS | m004 and its dependents |
| errors-per-run | semantic: 10 mistakes reported once | 10 of 10 | all, once | PASS | 0 reported twice or more; 0 on other lines |
| errors-per-run | mixed: 10 mistakes reported once | 10 of 10 | all, once | PASS | 0 reported twice or more; 0 on other lines |
| diag-location | diagnostics on the mistake's line | 98.5% | ≥ 95.0% | PASS | 66 of 67; misses: operator-line-break@9 |
| fixit-safety | fix-its that add no error | 100.0% | ≥ 100.0% | PASS | 48 of 48 alternatives safe, 48 clean |
| fmt | hd fmt, 10k lines | 41 ms | ≤ 200 ms | PASS |  |
| fmt | second hd fmt changes nothing | no change | idempotent | PASS |  |
| check-cost | checked run time / unchecked run time | 2.42x | ≤ 1.30x | FAIL | median of 7 interleaved paired ratios; checked 298 ms, unchecked 122 ms |
| dev-speed | geomean dev / optimized | 2.06x | ≤ 4.00x | PASS | fib 0.99x (dev minus optimized -0.03 ms/run), sum 3.77x (dev minus optimized 18.40 ms/run), string-build 2.66x (dev minus optimized 5.63 ms/run), map 2.60x (dev minus optimized 6.13 ms/run), sort 1.43x (dev minus optimized 2.67 ms/run) |
| dev-speed | worst case dev / optimized | 3.77x | ≤ 10.00x | PASS | sum |
| proptest-perf | property cases per second | 130k/s | ≥ 100k/s | PASS | 6000 extra cases took 46 ms; hd test, median of 3 |
| proptest-perf | time to shrink a known failure | 3.0 ms | ≤ 1000 ms | PASS | seed 7, minimum price 1000, shrink=500 minus shrink=0, median of 3 |
| unit-test-perf | 1,000 unit tests, warm | 57 ms | ≤ 1000 ms | PASS |  |
| unit-test-perf | overhead per unit test | 34 µs | ≤ 1000 µs | PASS | 0 selected: 15 ms, 100 tests: 25 ms |
| integration-test-perf | setup per integration test program | 1.6 ms | ≤ 20 ms | PASS | 0, 2, 10: 21.0, 25.0, 37.0 ms. Fitted startup 21.4 ms. |
| integration-test-perf | cost per doc test | 4.0 ms | ≤ 20 ms | PASS | 0, 2, 10: 20.0, 27.0, 60.0 ms. Fitted startup 19.5 ms. |

## Pillar 2

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| resources | script | - | completes | FAIL | num-hd cold exited 101: error: fft/tests/axes.hd:45:16: ambiguous-type: a type argument has several instantiations through its bound; write it explicitly &#124; error: fft/tests/axes.hd:46:16: ambiguous-type: a type argument has several instantiations through its bound; write it explicitly |
| long-session | RSS growth, REPL inputs 100 to 1000 | - | weekly | N/A | scheduled weekly on Sunday at 00 UTC |
| startup | hd --version: wall time | 3.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: CPU time | 1.5 ms | ≤ 20 ms | PASS | CPU per launch including shell overhead, 20 sequential invocations |
| startup | hd --version: peak RSS | 7.3 MB | ≤ 10.0 MB | PASS | peak resident set including shared pages |
| startup | hd check empty.hd, just written: wall time | 13 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: CPU time | 13 ms | ≤ 20 ms | PASS | CPU per launch including shell overhead, 20 sequential invocations |
| startup | hd check empty.hd, just written: peak RSS | 61.0 MB | ≤ 10.0 MB | FAIL | peak resident set including shared pages |
| startup | hd check empty.hd, settled: wall time | 13 ms | ≤ 20 ms | PASS | Timing change ≤10%: noise. |
| startup | hd check empty.hd, settled: CPU time | 13 ms | ≤ 20 ms | PASS | CPU per launch including shell overhead, 20 sequential invocations Timing change ≤10%: noise. |
| startup | hd check empty.hd, settled: peak RSS | 59.9 MB | ≤ 10.0 MB | FAIL | peak resident set including shared pages |
| concurrency | same edits, p95 latency at N = 4 vs N = 1 | 1.81x | ≤ 1.50x | FAIL | same edits, 4 logical CPUs, p95 105 ms vs solo 58 ms, 38/s, CPU/completion 65 ms |
| concurrency | same edits, p95 latency at N = 16 vs N = 1 | 6.72x | ≤ 6.00x | FAIL | same edits, 4 logical CPUs, p95 390 ms vs solo 58 ms, 41/s, CPU/completion 66 ms |
| concurrency | distinct edits, p95 latency at N = 4 vs N = 1 | 2.02x | ≤ 1.50x | FAIL | distinct edits, 4 logical CPUs, p95 117 ms vs solo 58 ms, 34/s, CPU/completion 70 ms |
| concurrency | distinct edits, p95 latency at N = 16 vs N = 1 | 6.74x | ≤ 6.00x | FAIL | distinct edits, 4 logical CPUs, p95 391 ms vs solo 58 ms, 41/s, CPU/completion 78 ms |
| disk | artifacts per worktree | 15148 B | ≤ 10.0 MB | PASS | 11 files, shared 31094042 B. Four trees: private 60370 B, shared 32092855 B, shared growth 998813 B |
| disk | toolchain, once per machine | 79.6 MB | recorded, no target | PASS | toolchain files: /home/runner/work/hd-lang/hd-lang/target/dist/hd |
| parallel-speedup | speedup, 50k lines, 4 threads on 2 cores vs 1 | 1.16x | ≥ 1.20x | FAIL | by --jobs |
| cache-contention | dependency cache, 8 concurrent fetches: no corruption | intact | no corruption | PASS |  |
| cache-contention | dependency cache, 8 concurrent fetches: fetched once | 360 B | one fetch | PASS | one check 360 pack bytes, 2 connections. Parallel: 2 connections |
| cache-contention | compilation cache, 8 concurrent checks: no corruption | intact | no corruption | PASS |  |
| cache-contention | compilation cache, 8 concurrent checks: modules checked | 9 | one cold check, zero warm | PASS | one cold check: 9.0 modules. Eight warm checks: 0.0. |
| cache-growth | cache size after 100 edits, cap 5 MB | 19.4 MB | ≤ 5.0 MB | FAIL | cap set by HD_CACHE_MAX_SIZE |
| io-per-check | source files read, warm check after one edit | 1 | ≤ 1 | PASS | 79 stat'ed; 79 source files; edited src/m039.hd |
| fetch-dedup | connections to the remote, 4 worktrees | 2 | = the first worktree's | PASS | first tree 2 connections, 360 pack bytes. Four trees 360 pack bytes. |

## Pillar 3

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| runtime | string-build: Wasmtime / go | 1.42x | ≤ 1.50x | PASS | validated output, median of 3 fresh processes, hd 17 ms, go 12 ms. Sampled 2 of 24 matched workloads. |
| runtime | string-build: Wasmtime / rust | 4.25x | ≤ 1.50x | FAIL | validated output, median of 3 fresh processes, hd 17 ms, rust 4.0 ms. Sampled 2 of 24 matched workloads. |
| runtime | brainfuck: Wasmtime / go | 1.29x | ≤ 1.50x | PASS | validated output, median of 3 fresh processes, hd 2071 ms, go 1600 ms. Sampled 2 of 24 matched workloads. |
| runtime | brainfuck: Wasmtime / rust | 1.32x | ≤ 1.50x | PASS | validated output, median of 3 fresh processes, hd 2071 ms, rust 1568 ms. Sampled 2 of 24 matched workloads. |
| allocations | guest allocator calls per iteration | unknown | zero in loops, at most one in a chain | N/A | requires checked audit runtime event counters |
| size-startup-heap | tiny program, release Wasm size | 5014 B | ≤ 2048 B | FAIL | benchmarks: fib 4901 B, sum 4731 B, string-build 7932 B, map 8142 B, sort 11862 B |
| size-startup-heap | tiny program, start to first output | 11 ms | ≤ 5.0 ms | FAIL | release build, run as hd FILE.cwasm |
| size-startup-heap | peak RSS above baseline, map: hd / Node | 0.01x | ≤ 2.00x | PASS | process RSS above empty program: hd 0.2 MB, Node 14.5 MB. Guest heap unavailable. |
| size-startup-heap | peak RSS above baseline, string-build: hd / Node | noise | ≤ 2.00x | N/A | process RSS above empty program: hd -0.4 MB, Node 20.2 MB. Guest heap unavailable. |
| host-call-overhead | Console println, per call | 3.2 µs | ≤ 1.0 µs | FAIL | 100000 calls including I/O, less baseline; release build, run as hd FILE.cwasm |
| host-call-overhead | Fs read_text!, per call | 8.9 µs | ≤ 10 µs | PASS | 10000 calls including I/O, less baseline; release build, run as hd FILE.cwasm |
| host-call-overhead | serde boundary (list_dir!), per call | 16 µs | ≤ 5.0 µs | FAIL | 10000 calls including I/O, less baseline; release build, run as hd FILE.cwasm |
| suspension-overhead | await of a ready value, per await | noise | ≤ 100 ns | N/A | no positive median difference from the empty loop |
| suspension-overhead | all! of two ready tasks, throughput | 16.7M/s | ≥ 1.0M/s | PASS | 120 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | race! of two ready tasks, throughput | 10.5M/s | ≥ 1.0M/s | PASS | 190 ns per iteration; release build, run as hd FILE.cwasm |
| serde-throughput | JSON encode, hd / Node MB/s | 0.41x | ≥ 0.50x | FAIL | 7 paired ratios, p25 0.40x, p75 0.41x; hd 246 MB/s (45488 B document), Node 607 MB/s; HD work 528 ms over 3000 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| serde-throughput | JSON decode, hd / Node MB/s | 0.55x | ≥ 0.50x | PASS | 7 paired ratios, p25 0.54x, p75 0.56x; hd 128 MB/s (45488 B document), Node 231 MB/s; HD work 510 ms over 1500 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | string build, hd / Node MB/s | 7.91x | ≥ 0.50x | PASS | 7 paired ratios, p25 7.73x, p75 8.15x; hd 1476 MB/s (1088890 B document), Node 185 MB/s; HD work 394 ms over 560 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | split, hd / Node MB/s | 1.54x | ≥ 0.50x | PASS | 7 paired ratios, p25 1.52x, p75 1.55x; hd 577 MB/s (1088890 B document), Node 375 MB/s; HD work 450 ms over 250 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | regex find_all, hd / Node MB/s | 0.99x | ≥ 0.50x | PASS | 7 paired ratios, p25 0.98x, p75 1.04x; hd 121 MB/s (1088890 B document), Node 122 MB/s; HD work 514 ms over 60 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| dead-code | Wasm bytes per 1,000 lines | 7941 B | ≤ 10240 B | PASS | 15694 B at 1075 lines, 87172 B at 10076 lines; release build, run as hd FILE.wasm |
| dead-code | no unused std in the program | none | none | PASS | 922 B either way; checked sizes, and import and export names |
| long-run-memory | RSS growth after warm-up, 10 min | - | ≤ 10.0 MB | N/A | scheduled weekly on Sunday at 00 UTC |

## Correctness gate

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| conformance | node and wasmtime pass rate, known failures excluded | unknown | ≥ 100.0% | N/A | Missing or incomplete CI evidence for this commit |
| conformance | checked pass rate, known failures excluded | unknown | ≥ 100.0% | N/A | Missing or incomplete CI evidence for this commit |
| conformance | optimized pass rate, known failures excluded | unknown | ≥ 100.0% | N/A | Missing or incomplete CI evidence for this commit |
| conformance | checked optimized pass rate, known failures excluded | unknown | ≥ 100.0% | N/A | Missing or incomplete CI evidence for this commit |
| conformance | CLI pass rate, known failures excluded | unknown | ≥ 100.0% | N/A | Missing or incomplete CI evidence for this commit |
| conformance | listed known failures | 0 | ≤ 0 | PASS | KNOWN_FAILURES.tsv |
| incremental-soundness | incremental equals clean, after each edit | 100.0% | ≥ 100.0% | PASS | 20 of 20 runs matched over 16 edits |

## Recent runs

- [2026-12-27T18](daily/2026-12-27T18.json)
- [2026-12-27T03](daily/2026-12-27T03.json)
- [2026-12-26T17](daily/2026-12-26T17.json)
- [2026-12-26T04](daily/2026-12-26T04.json)
- [2026-12-25T18](daily/2026-12-25T18.json)
- [2026-12-25T04](daily/2026-12-25T04.json)
- [2026-12-24T18](daily/2026-12-24T18.json)
- [2026-12-24T04](daily/2026-12-24T04.json)
- [2026-12-23T19](daily/2026-12-23T19.json)
- [2026-12-22T19](daily/2026-12-22T19.json)
- [2026-12-22T05](daily/2026-12-22T05.json)
- [2026-12-21T21](daily/2026-12-21T21.json)
- [2026-12-21T03](daily/2026-12-21T03.json)
- [2026-12-20T17](daily/2026-12-20T17.json)
- [2026-12-20T03](daily/2026-12-20T03.json)
- [2026-12-19T22](daily/2026-12-19T22.json)
- [2026-12-19T21](daily/2026-12-19T21.json)
- [2026-12-19T20](daily/2026-12-19T20.json)
- [2026-12-19T17](daily/2026-12-19T17.json)
- [2026-12-19T03](daily/2026-12-19T03.json)
- [2026-12-18T18](daily/2026-12-18T18.json)
- [2026-12-18T03](daily/2026-12-18T03.json)
- [2026-12-17T18](daily/2026-12-17T18.json)
- [2026-12-17T04](daily/2026-12-17T04.json)
- [2026-12-16T21](daily/2026-12-16T21.json)
- [2026-12-16T11](daily/2026-12-16T11.json)
- [2026-12-16T06](daily/2026-12-16T06.json)
- [2026-12-15T17](daily/2026-12-15T17.json)
