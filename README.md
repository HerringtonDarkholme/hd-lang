# Daily goal metrics

Finished: 2026-12-14T04:15:42.617Z. Commit: 98bfa37f513e7f0ae17966e9e27127a17200c5f7.
Machine: ubuntu-latest, 4 CPUs (AMD EPYC 7763 64-Core Processor).
Compiler: target/dist/hd.

299 passed, 17 failed, 0 n/a.

Timing movements of 10% or less are flagged as noise, not regressions.

## Changed since the previous run

- edit-latency: p50 check after an edit: pass 28 ms → pass 39 ms
- edit-latency: p95 check after an edit: pass 30 ms → pass 42 ms
- cold-check: median cold check, 10k lines: pass 198 ms → pass 260 ms
- test-latency: median edit-then-test: pass 131 ms → pass 168 ms
- pathological: overlapping-from: time at 4x: pass 116 ms → pass 162 ms
- pathological: deep-blocks: time at 4x: pass 106 ms → pass 143 ms
- pathological: deep-parens: time at 4x: pass 103 ms → pass 149 ms
- pathological: method-chain: time at 4x: pass 101 ms → pass 143 ms
- pathological: iterator-chain: time at 4x: pass 106 ms → pass 156 ms
- pathological: wide-list-literal: time at 4x: pass 168 ms → pass 263 ms
- pathological: large-enum-match: time at 4x: pass 107 ms → pass 145 ms
- pathological: deep-generic: time at 4x: pass 100 ms → pass 154 ms
- pathological: question-chain: time at 4x: pass 105 ms → pass 139 ms
- pathological: big-file: time at 4x: pass 175 ms → pass 266 ms
- pathological: big-file: growth exponent: pass noise → fail 1.33
- fmt: hd fmt, 10k lines: pass 20 ms → pass 33 ms
- check-cost: checked run time / unchecked run time: fail 2.24x → fail 2.66x
- long-session: RSS growth, REPL inputs 100 to 1000: fail 32.5 MB → pass 4.4 MB
- startup: hd check empty.hd, just written: wall time: pass 4.0 ms → pass 5.0 ms
- proptest-perf: time to shrink a known failure: pass 4.0 ms → pass 8.0 ms
- unit-test-perf: 1,000 unit tests, warm: pass 58 ms → pass 112 ms
- unit-test-perf: overhead per unit test: pass 0.0 ms → pass 0.1 ms
- integration-test-perf: setup per integration test program: pass 0.8 ms → pass 2.2 ms
- integration-test-perf: total time growth in programs: pass 0.275 → pass 0.456
- integration-test-perf: cost per doc test: pass 5.9 ms → pass 8.8 ms
- runtime: fib: hd / Node: pass 0.46x → pass 0.36x
- runtime: sum: hd / Node: pass 0.10x → pass 0.12x
- runtime: map: hd / Node: pass 0.75x → pass 1.01x
- allocations: counted loop, bytes per iteration: pass 0.00 B/iter → pass 0.02 B/iter
- allocations: list loop, bytes per iteration: fail - → pass 0.02 B/iter
- allocations: map loop, bytes per iteration: fail - → pass 0.00 B/iter
- size-startup-heap: peak heap, map: hd / Node: pass 0.51x → pass 0.57x
- host-call-overhead: Console println, per call: fail 1.2 µs → fail 3.2 µs
- host-call-overhead: Fs read_text!, per call: pass 2.9 µs → pass 9.6 µs
- host-call-overhead: serde boundary (list_dir!), per call: fail 7.0 µs → fail 20 µs
- suspension-overhead: await of a ready value, per await: pass 0.00 ns → pass 5.0 ns
- suspension-overhead: all! of two ready tasks, throughput: pass 20.0M/s → pass 10.5M/s
- suspension-overhead: race! of two ready tasks, throughput: pass 10.3M/s → pass 7.5M/s
- text-throughput: split, hd / Node MB/s: pass 1.65x → pass 1.45x
- conformance: pass rate, known failures excluded: fail 94.7% → pass 100.0%
- conformance: listed known failures: fail 164 → fail 5

## Pillar 1

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| edit-latency | p50 check after an edit | 39 ms | ≤ 50 ms | PASS |  |
| edit-latency | p95 check after an edit | 42 ms | ≤ 200 ms | PASS |  |
| cold-check | median cold check, 10k lines | 260 ms | ≤ 1000 ms | PASS |  |
| test-latency | median edit-then-test | 168 ms | ≤ 300 ms | PASS |  |
| mistakes | programs with exactly one diagnostic | 100.0% | ≥ 95.0% | PASS | 67 of 67 |
| mistakes | one diagnostic with the expected code | 100.0% | ≥ 95.0% | PASS | 67 of 67 |
| mistakes | fix-it makes hd check pass | 53.7% | ≥ 80.0% | FAIL | 36 of 67 resolved; 36 offered a fix-it |
| mistakes | largest diagnostic text (bytes / 4) | 70 tokens | ≤ 60 tokens | FAIL | largest: mut-on-binding-type; median 35 tokens, 140 B; 63 of 67 within |
| mistakes | largest diagnostic JSON (bytes / 4) | 184 tokens | ≤ 60 tokens | FAIL | largest: interpolate-optional, 735 B; median 76 tokens, 303 B; 67 diagnostics |
| answer-size | hd doc of a data type | 153 B | ≤ 1000 B | PASS |  |
| answer-size | one failing hd test, text | 319 B | ≤ 800 B | PASS |  |
| answer-size | one failing test, JSON object | 139 B | ≤ 400 B | PASS |  |
| answer-size | one diagnostic, JSON object | 159 B | ≤ 600 B | PASS |  |
| determinism | inputs with byte-identical output | 8 of 8 | all identical | PASS |  |
| pathological | overlapping-from: time at 4x | 162 ms | ≤ 2000 ms | PASS |  |
| pathological | overlapping-from: peak RSS at 4x | 97.2 MB | ≤ 200.0 MB | PASS |  |
| pathological | overlapping-from: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 143.0 → 162.0 ms, start-up 143.0 ms |
| pathological | deep-blocks: time at 4x | 143 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-blocks: peak RSS at 4x | 87.2 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-blocks: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 151.0 → 143.0 ms, start-up 143.0 ms |
| pathological | deep-parens: time at 4x | 149 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-parens: peak RSS at 4x | 87.5 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-parens: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 138.0 → 149.0 ms, start-up 143.0 ms |
| pathological | method-chain: time at 4x | 143 ms | ≤ 2000 ms | PASS |  |
| pathological | method-chain: peak RSS at 4x | 87.8 MB | ≤ 200.0 MB | PASS |  |
| pathological | method-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 150.0 → 143.0 ms, start-up 143.0 ms |
| pathological | iterator-chain: time at 4x | 156 ms | ≤ 2000 ms | PASS |  |
| pathological | iterator-chain: peak RSS at 4x | 89.2 MB | ≤ 200.0 MB | PASS |  |
| pathological | iterator-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 143.0 → 156.0 ms, start-up 143.0 ms |
| pathological | wide-list-literal: time at 4x | 263 ms | ≤ 2000 ms | PASS |  |
| pathological | wide-list-literal: peak RSS at 4x | 117.2 MB | ≤ 200.0 MB | PASS |  |
| pathological | wide-list-literal: growth exponent | 1.26 | ≤ 1.30 | PASS | 2x→4x; 193.0 → 263.0 ms, start-up 143.0 ms |
| pathological | large-enum-match: time at 4x | 145 ms | ≤ 2000 ms | PASS |  |
| pathological | large-enum-match: peak RSS at 4x | 91.6 MB | ≤ 200.0 MB | PASS |  |
| pathological | large-enum-match: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 139.0 → 145.0 ms, start-up 143.0 ms |
| pathological | deep-generic: time at 4x | 154 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-generic: peak RSS at 4x | 87.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-generic: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 141.0 → 154.0 ms, start-up 143.0 ms |
| pathological | question-chain: time at 4x | 139 ms | ≤ 2000 ms | PASS |  |
| pathological | question-chain: peak RSS at 4x | 93.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | question-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 144.0 → 139.0 ms, start-up 143.0 ms |
| pathological | big-file: time at 4x | 266 ms | ≤ 2000 ms | PASS |  |
| pathological | big-file: peak RSS at 4x | 131.5 MB | ≤ 200.0 MB | PASS |  |
| pathological | big-file: growth exponent | 1.33 | ≤ 1.30 | FAIL | 2x→4x; 192.0 → 266.0 ms, start-up 143.0 ms |
| scale | fn-items check | 4.11x | ≤ 5x | PASS | hashes 169572 → 696426 (4.11x, limit 5.00x) |
| scale | fn-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 24500 → 98000 (4.00x, limit 5.00x) |
| scale | fn-items build | 4.07x | ≤ 5x | PASS | hashes 539461 → 2194614 (4.07x, limit 5.00x) |
| scale | bang-chain check | 4.11x | ≤ 5x | PASS | hashes 165158 → 678316 (4.11x, limit 5.00x) |
| scale | bang-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 20500 → 82000 (4.00x, limit 5.00x) |
| scale | bang-chain build | 4.07x | ≤ 5x | PASS | hashes 509945 → 2076507 (4.07x, limit 5.00x) |
| scale | struct-items check | 4.09x | ≤ 5x | PASS | hashes 179441 → 733978 (4.09x, limit 5.00x) |
| scale | struct-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 48000 → 192000 (4.00x, limit 5.00x) |
| scale | struct-items build | 4.02x | ≤ 5x | PASS | hashes 721939 → 2904806 (4.02x, limit 5.00x) |
| scale | enum-items check | 4.07x | ≤ 5x | PASS | hashes 461810 → 1878939 (4.07x, limit 5.00x) |
| scale | enum-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 94000 → 376000 (4.00x, limit 5.00x) |
| scale | enum-items build | 4.03x | ≤ 5x | PASS | hashes 1499718 → 6047759 (4.03x, limit 5.00x) |
| scale | trait-items check | 4.03x | ≤ 5x | PASS | hashes 843998 → 3397605 (4.03x, limit 5.00x) |
| scale | trait-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 90000 → 360000 (4.00x, limit 5.00x) |
| scale | trait-items build | 4.04x | ≤ 5x | PASS | hashes 1810762 → 7319320 (4.04x, limit 5.00x) |
| scale | impl-methods check | 4.14x | ≤ 5x | PASS | hashes 253188 → 1047566 (4.14x, limit 5.00x) |
| scale | impl-methods fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 34000 → 136000 (4.00x, limit 5.00x) |
| scale | impl-methods build | 4.07x | ≤ 5x | PASS | hashes 797880 → 3244880 (4.07x, limit 5.00x) |
| scale | traits-of-one-struct check | 4.05x | ≤ 5x | PASS | hashes 605435 → 2454511 (4.05x, limit 5.00x) |
| scale | traits-of-one-struct fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 58500 → 234000 (4.00x, limit 5.00x) |
| scale | traits-of-one-struct build | 4.06x | ≤ 5x | PASS | hashes 1215287 → 4934743 (4.06x, limit 5.00x) |
| scale | impls-of-one-trait check | 4.06x | ≤ 5x | PASS | hashes 532433 → 2163317 (4.06x, limit 5.00x) |
| scale | impls-of-one-trait fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 58500 → 234000 (4.00x, limit 5.00x) |
| scale | impls-of-one-trait build | 4.03x | ≤ 5x | PASS | hashes 1541988 → 6220987 (4.03x, limit 5.00x) |
| scale | operator-impls check | 4.05x | ≤ 5x | PASS | hashes 673578 → 2724660 (4.05x, limit 5.00x) |
| scale | operator-impls fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 92000 → 368000 (4.00x, limit 5.00x) |
| scale | operator-impls build | 4.03x | ≤ 5x | PASS | hashes 1597611 → 6443791 (4.03x, limit 5.00x) |
| scale | derive-items check | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | derive-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 82000 → 328000 (4.00x, limit 5.00x) |
| scale | derive-items build | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | dyn-values check | 4.04x | ≤ 5x | PASS | hashes 774282 → 3130932 (4.04x, limit 5.00x) |
| scale | dyn-values fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 62000 → 248000 (4.00x, limit 5.00x) |
| scale | dyn-values build | 4.01x | ≤ 5x | PASS | hashes 6588326 → 26386462 (4.01x, limit 5.00x) |
| scale | consts check | 4.20x | ≤ 5x | PASS | hashes 44952 → 188675 (4.20x, limit 5.00x) |
| scale | consts fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | consts build | 4.03x | ≤ 5x | PASS | hashes 263822 → 1063246 (4.03x, limit 5.00x) |
| scale | local-items check | 4.06x | ≤ 5x | PASS | hashes 518571 → 2106345 (4.06x, limit 5.00x) |
| scale | local-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 79500 → 318000 (4.00x, limit 5.00x) |
| scale | local-items build | 4.04x | ≤ 5x | PASS | hashes 1436313 → 5798271 (4.04x, limit 5.00x) |
| scale | syntax-items check | 4.01x | ≤ 5x | PASS | held_types 2394 → 9594 (4.01x, limit 5.00x) |
| scale | syntax-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 321000 → 1284000 (4.00x, limit 5.00x) |
| scale | syntax-items build | 4.01x | ≤ 5x | PASS | held_types 2394 → 9594 (4.01x, limit 5.00x) |
| scale | struct-chain check | 4.16x | ≤ 5x | PASS | hashes 123849 → 515481 (4.16x, limit 5.00x) |
| scale | struct-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 21000 → 84000 (4.00x, limit 5.00x) |
| scale | struct-chain-values check | 4.09x | ≤ 5x | PASS | hashes 99969 → 408667 (4.09x, limit 5.00x) |
| scale | struct-chain-values fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | struct-chain-values build | 4.03x | ≤ 5x | PASS | hashes 232344 → 935402 (4.03x, limit 5.00x) |
| scale | modules check | 4.02x | ≤ 5x | PASS | hashes 830099 → 3334031 (4.02x, limit 5.00x) |
| scale | modules fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 36000 → 144000 (4.00x, limit 5.00x) |
| scale | modules build | 4.03x | ≤ 5x | PASS | hashes 1207386 → 4865126 (4.03x, limit 5.00x) |
| scale | use-names check | 4.10x | ≤ 5x | PASS | hashes 178050 → 729483 (4.10x, limit 5.00x) |
| scale | use-names fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 36000 → 144000 (4.00x, limit 5.00x) |
| scale | use-names build | 4.06x | ≤ 5x | PASS | hashes 548536 → 2228513 (4.06x, limit 5.00x) |
| scale | generic-fns check | 4.07x | ≤ 5x | PASS | hashes 256564 → 1045030 (4.07x, limit 5.00x) |
| scale | generic-fns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 41500 → 166000 (4.00x, limit 5.00x) |
| scale | generic-fns build | 4.04x | ≤ 5x | PASS | hashes 933353 → 3769042 (4.04x, limit 5.00x) |
| scale | generic-params check | 4.01x | ≤ 5x | PASS | hashes 10260 → 41146 (4.01x, limit 5.00x) |
| scale | generic-params fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 1800 → 7200 (4.00x, limit 5.00x) |
| scale | generic-params build | 4.05x | ≤ 5x | PASS | hashes 21966 → 89062 (4.05x, limit 5.00x) |
| scale | param-bounds check | 4.07x | ≤ 5x | PASS | hashes 45565 → 185324 (4.07x, limit 5.00x) |
| scale | param-bounds fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 7100 → 28400 (4.00x, limit 5.00x) |
| scale | param-bounds build | 4.05x | ≤ 5x | PASS | hashes 56888 → 230376 (4.05x, limit 5.00x) |
| scale | type-defaults check | 4.01x | ≤ 5x | PASS | hashes 1023278 → 4101241 (4.01x, limit 5.00x) |
| scale | type-defaults fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 118000 → 472000 (4.00x, limit 5.00x) |
| scale | type-defaults build | 4.03x | ≤ 5x | PASS | hashes 2119981 → 8533837 (4.03x, limit 5.00x) |
| scale | alias-chain check | 4.00x | ≤ 5x | PASS | type_nodes 3399 → 13599 (4.00x, limit 5.00x) |
| scale | alias-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 9200 → 36800 (4.00x, limit 5.00x) |
| scale | alias-chain build | 4.00x | ≤ 5x | PASS | type_nodes 3399 → 13599 (4.00x, limit 5.00x) |
| scale | row-chain check | 4.09x | ≤ 5x | PASS | hashes 197779 → 808430 (4.09x, limit 5.00x) |
| scale | row-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 35000 → 140000 (4.00x, limit 5.00x) |
| scale | row-chain build | 4.06x | ≤ 5x | PASS | hashes 589512 → 2392261 (4.06x, limit 5.00x) |
| scale | row-traits check | 4.00x | ≤ 5x | PASS | scope_probes 2200 → 8800 (4.00x, limit 5.00x) |
| scale | row-traits fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 7400 → 29600 (4.00x, limit 5.00x) |
| scale | row-traits build | 4.00x | ≤ 5x | PASS | scope_probes 2200 → 8800 (4.00x, limit 5.00x) |
| scale | closures check | 4.03x | ≤ 5x | PASS | hashes 164558 → 663674 (4.03x, limit 5.00x) |
| scale | closures fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 28000 → 112000 (4.00x, limit 5.00x) |
| scale | closures build | 4.02x | ≤ 5x | PASS | hashes 880667 → 3536639 (4.02x, limit 5.00x) |
| scale | generic-local-fns check | 4.10x | ≤ 5x | PASS | hashes 205961 → 845029 (4.10x, limit 5.00x) |
| scale | generic-local-fns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 42000 → 168000 (4.00x, limit 5.00x) |
| scale | generic-local-fns build | 4.03x | ≤ 5x | PASS | hashes 1144206 → 4612537 (4.03x, limit 5.00x) |
| scale | let-statements check | 4.09x | ≤ 5x | PASS | hashes 33077 → 135445 (4.09x, limit 5.00x) |
| scale | let-statements fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 20000 → 80000 (4.00x, limit 5.00x) |
| scale | let-statements build | 4.10x | ≤ 5x | PASS | hashes 286963 → 1175114 (4.10x, limit 5.00x) |
| scale | matches check | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | matches fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 47000 → 188000 (4.00x, limit 5.00x) |
| scale | matches build | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | enum-arms check | 4.23x | ≤ 5x | PASS | hashes 54257 → 229687 (4.23x, limit 5.00x) |
| scale | enum-arms fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 22500 → 90000 (4.00x, limit 5.00x) |
| scale | enum-arms build | 4.05x | ≤ 5x | PASS | hashes 222869 → 901738 (4.05x, limit 5.00x) |
| scale | tuple-patterns check | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | tuple-patterns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 27500 → 110000 (4.00x, limit 5.00x) |
| scale | tuple-patterns build | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | range-patterns check | 4.08x | ≤ 5x | PASS | hashes 230639 → 940848 (4.08x, limit 5.00x) |
| scale | range-patterns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 59000 → 236000 (4.00x, limit 5.00x) |
| scale | range-patterns build | 4.04x | ≤ 5x | PASS | hashes 948315 → 3827193 (4.04x, limit 5.00x) |
| scale | wide-struct check | 4.13x | ≤ 5x | PASS | hashes 45331 → 187349 (4.13x, limit 5.00x) |
| scale | wide-struct fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 27000 → 108000 (4.00x, limit 5.00x) |
| scale | wide-struct build | 4.02x | ≤ 5x | PASS | hashes 275243 → 1105838 (4.02x, limit 5.00x) |
| scale | call-args check | 4.00x | ≤ 5x | PASS | type_nodes 400 → 1600 (4.00x, limit 5.00x) |
| scale | call-args fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 400 → 1600 (4.00x, limit 5.00x) |
| scale | call-args build | 4.00x | ≤ 5x | PASS | lexed_bytes 400 → 1600 (4.00x, limit 5.00x) |
| scale | binary-chain check | 4.00x | ≤ 5x | PASS | lexed_bytes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | binary-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | binary-chain build | 4.01x | ≤ 5x | PASS | hashes 38251 → 153388 (4.01x, limit 5.00x) |
| scale | interpolation check | 4.00x | ≤ 5x | PASS | lexed_bytes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | interpolation fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | interpolation build | 4.07x | ≤ 5x | PASS | hashes 885198 → 3601042 (4.07x, limit 5.00x) |
| scale | list-literal check | 4.00x | ≤ 5x | PASS | hashes 68871 → 275502 (4.00x, limit 5.00x) |
| scale | list-literal fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 6000 → 24000 (4.00x, limit 5.00x) |
| scale | list-literal build | 4.00x | ≤ 5x | PASS | hashes 559187 → 2238813 (4.00x, limit 5.00x) |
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
| scale | option-nest check | 4.19x | ≤ 5x | PASS | hashes 1811 → 7593 (4.19x, limit 5.00x) |
| scale | option-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | option-nest build | 4.00x | ≤ 5x | PASS | use_facts 1392 → 5568 (4.00x, limit 5.00x) |
| scale | list-type-nest check | 4.11x | ≤ 5x | PASS | hashes 5984 → 24576 (4.11x, limit 5.00x) |
| scale | list-type-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | list-type-nest build | 4.68x | ≤ 5x | PASS | hashes 433403 → 2027597 (4.68x, limit 5.00x) |
| scale | generic-nest check | 4.30x | ≤ 5x | PASS | hashes 1160 → 4985 (4.30x, limit 5.00x) |
| scale | generic-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-nest build | 4.65x | ≤ 5x | PASS | hashes 6199 → 28847 (4.65x, limit 5.00x) |
| scale | paren-nest check | 3.63x | ≤ 5x | PASS | allocs 387 → 1405 (3.63x, limit 5.00x) |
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
| scale | tuple-nest check | 4.04x | ≤ 5x | PASS | hashes 2050 → 8289 (4.04x, limit 5.00x) |
| scale | tuple-nest fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 336 → 1344 (4.00x, limit 5.00x) |
| scale | tuple-nest build | 4.00x | ≤ 5x | PASS | hashes 13540 → 54160 (4.00x, limit 5.00x) |
| scale | tuple-nest-string check | 4.01x | ≤ 5x | PASS | hashes 2070 → 8310 (4.01x, limit 5.00x) |
| scale | tuple-nest-string fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 384 → 1536 (4.00x, limit 5.00x) |
| scale | tuple-nest-string build | 4.31x | ≤ 5x | PASS | control 406 → 1750 (4.31x, limit 5.00x) |
| scale | if-expr-nest check | 3.75x | ≤ 5x | PASS | hashes 361 → 1354 (3.75x, limit 5.00x) |
| scale | if-expr-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | if-expr-nest build | 3.87x | ≤ 5x | PASS | use_facts 718 → 2782 (3.87x, limit 5.00x) |
| scale | call-nest check | 3.82x | ≤ 5x | PASS | hashes 528 → 2019 (3.82x, limit 5.00x) |
| scale | call-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | call-nest build | 3.21x | ≤ 5x | PASS | hashes 4072 → 13081 (3.21x, limit 5.00x) |
| scale | index-nest check | 4.03x | ≤ 5x | PASS | hashes 3149 → 12680 (4.03x, limit 5.00x) |
| scale | index-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | index-nest build | 4.00x | ≤ 5x | PASS | use_facts 1216 → 4864 (4.00x, limit 5.00x) |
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
| diag-location | diagnostics on the mistake's line | 98.5% | ≥ 95.0% | PASS | 66 of 67; misses: operator-line-break@9 |
| fixit-safety | fix-its that add no error | 100.0% | ≥ 100.0% | PASS | 36 of 36 safe |
| fmt | hd fmt, 10k lines | 33 ms | ≤ 200 ms | PASS |  |
| fmt | second hd fmt changes nothing | no change | idempotent | PASS |  |
| check-cost | checked run time / unchecked run time | 2.66x | ≤ 1.30x | FAIL | median of 7 interleaved paired ratios; checked 390 ms, unchecked 147 ms |
| dev-speed | geomean dev / optimized | 1.74x | ≤ 4.00x | PASS | fib 0.95x, sum 1.54x, string-build 3.58x, map 1.61x, sort 1.87x |
| dev-speed | worst case dev / optimized | 3.58x | ≤ 10.00x | PASS | string-build |

## Pillar 2

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| resources | warm check, 10k lines: CPU time | 0.0 ms | ≤ 200 ms | PASS |  |
| resources | warm check, 10k lines: peak RSS | 25.9 MB | ≤ 50.0 MB | PASS |  |
| resources | check, small, cold | 0.22 CPU-s, 91.9 MB | completes ≤ 30 s | PASS | wall 134 ms |
| resources | check, small, warm | 0.00 CPU-s, 26.2 MB | completes ≤ 30 s | PASS | wall 6.0 ms |
| resources | test, small, cold | 1.50 CPU-s, 214.6 MB | completes ≤ 30 s | PASS | wall 843 ms |
| resources | test, small, warm | 0.03 CPU-s, 50.9 MB | completes ≤ 30 s | PASS | wall 26 ms |
| resources | build, small, cold | 1.30 CPU-s, 193.3 MB | completes ≤ 30 s | PASS | wall 725 ms |
| resources | build, small, warm | 0.00 CPU-s, 26.5 MB | completes ≤ 30 s | PASS | wall 7.0 ms |
| resources | check, 10k, cold | 0.47 CPU-s, 128.1 MB | completes ≤ 30 s | PASS | wall 263 ms |
| resources | check, 10k, warm | 0.00 CPU-s, 25.9 MB | completes ≤ 30 s | PASS | wall 8.0 ms |
| resources | test, 10k, cold | 2.26 CPU-s, 271.0 MB | completes ≤ 30 s | PASS | wall 1314 ms |
| resources | test, 10k, warm | 0.09 CPU-s, 65.7 MB | completes ≤ 30 s | PASS | wall 59 ms |
| resources | build, 10k, cold | 1.35 CPU-s, 197.2 MB | completes ≤ 30 s | PASS | wall 755 ms |
| resources | build, 10k, warm | 0.00 CPU-s, 26.1 MB | completes ≤ 30 s | PASS | wall 8.0 ms |
| resources | check, 50k, cold | 1.67 CPU-s, 284.8 MB | completes ≤ 150 s | PASS | wall 885 ms |
| resources | check, 50k, warm | 0.01 CPU-s, 30.4 MB | completes ≤ 150 s | PASS | wall 12 ms |
| resources | test, 50k, cold | 6.06 CPU-s, 544.7 MB | completes ≤ 150 s | PASS | wall 3625 ms |
| resources | test, 50k, warm | 0.33 CPU-s, 119.2 MB | completes ≤ 150 s | PASS | wall 198 ms |
| resources | build, 50k, cold | 1.42 CPU-s, 204.5 MB | completes ≤ 150 s | PASS | wall 801 ms |
| resources | build, 50k, warm | 0.01 CPU-s, 32.4 MB | completes ≤ 150 s | PASS | wall 13 ms |
| long-session | RSS growth, REPL inputs 100 to 1000 | 4.4 MB | ≤ 22.0 MB | PASS | RSS 145.5 MB at input 100, 146.7 MB at input 1000; build per input 224 ms at 50, 197 ms at 1000; 4 KiB pages |
| startup | hd --version: wall time | 4.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: peak RSS | 9.8 MB | ≤ 10.0 MB | PASS |  |
| startup | hd check empty.hd, just written: wall time | 5.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: peak RSS | 17.1 MB | ≤ 10.0 MB | FAIL |  |
| startup | hd check empty.hd, settled: wall time | 4.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: peak RSS | 17.0 MB | ≤ 10.0 MB | FAIL |  |
| concurrency | script | - | completes | FAIL | metric worker ended before replying |
| disk | artifacts per worktree | 0.1 MB | ≤ 10.0 MB | PASS | 10 files; HD_CACHE 23.3 MB, shared per user, not counted |
| disk | toolchain, once per machine | 37.1 MB | recorded, no target | PASS | toolchain files: /home/runner/work/hd-lang/hd-lang/target/dist/hd |
| parallel-speedup | speedup, 50k lines, 4 threads vs 1 | 2.28x | ≥ 2.40x | FAIL | by --jobs |
| cache-contention | dependency cache, 8 concurrent fetches: no corruption | intact | no corruption | PASS |  |
| cache-contention | dependency cache, 8 concurrent fetches: fetched once | 2 | ≤ 2, one check's connections | PASS | connections to the remote |
| cache-contention | compilation cache, 8 concurrent checks: no corruption | intact | no corruption | PASS |  |
| cache-contention | compilation cache, 8 concurrent checks: written once | 36 files | the files of one check's cache | PASS | one check alone: 36 files |
| cache-growth | cache size after 100 edits, cap 5 MB | 4.8 MB | ≤ 5.0 MB | PASS | cap set by HD_CACHE_MAX_SIZE |
| io-per-check | source files read, warm check after one edit | 1 | ≤ 1 | PASS | 80 stat'ed; 79 source files; edited src/m039.hd |
| fetch-dedup | connections to the remote, 4 worktrees | 2 | = the first worktree's | PASS | the first worktree's: 2 |

## Pillar 3

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| proptest-perf | property cases per second | 70k/s | ≥ 100k/s | FAIL | 6000 extra cases took 86 ms; hd test, median of 3 |
| proptest-perf | time to shrink a known failure | 8.0 ms | ≤ 1000 ms | PASS | shrink=500 minus shrink=0, median of 3 |
| unit-test-perf | 1,000 unit tests, warm | 112 ms | ≤ 1000 ms | PASS | the run reports 1000 of 1000 passed |
| unit-test-perf | overhead per unit test | 0.1 ms | ≤ 1.0 ms | PASS | 100 tests: 32 ms |
| integration-test-perf | setup per integration test program | 2.2 ms | ≤ 20 ms | PASS | 10 programs: 46 ms for 21 tests, 2.2 ms per test |
| integration-test-perf | total time growth in programs | 0.456 | exponent &lt; 1 (sublinear) | PASS | beyond the 0-program run: 12 ms at 2, 25 ms at 10 programs |
| integration-test-perf | cost per doc test | 8.8 ms | ≤ 20 ms | PASS | 10 doc tests: 105 ms; the run reports 11 of 11 passed |
| runtime | geomean hd / Node | 0.27x | ≤ 1.50x | PASS | 5 cases |
| runtime | fib: hd / Node | 0.36x | ≤ 3.00x | PASS | hd 3.3 ms (p10 3.3, p90 3.4), Node 9.3 ms; release build, run as hd FILE.cwasm |
| runtime | sum: hd / Node | 0.12x | ≤ 3.00x | PASS | hd 6.2 ms (p10 6.1, p90 6.4), Node 53 ms; release build, run as hd FILE.cwasm |
| runtime | string-build: hd / Node | 0.17x | ≤ 3.00x | PASS | hd 1.2 ms (p10 1.1, p90 1.2), Node 6.8 ms; release build, run as hd FILE.cwasm |
| runtime | map: hd / Node | 1.01x | ≤ 3.00x | PASS | hd 7.5 ms (p10 7.4, p90 7.5), Node 7.4 ms; release build, run as hd FILE.cwasm |
| runtime | sort: hd / Node | 0.21x | ≤ 3.00x | PASS | hd 5.3 ms (p10 5.3, p90 5.6), Node 25 ms; release build, run as hd FILE.cwasm |
| allocations | counted loop, bytes per iteration | 0.02 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | list loop, bytes per iteration | 0.02 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | map loop, bytes per iteration | 0.00 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | iterator chain, bytes per iteration | 0.00 B/iter | ≤ 1 allocation (≤ 32 B/iter) | PASS | release build, run as hd FILE.wasm |
| size-startup-heap | tiny program, release Wasm size | 49060 B | ≤ 2048 B | FAIL | benchmarks: fib 49182 B, sum 48972 B, string-build 50644 B, map 52953 B, sort 55284 B |
| size-startup-heap | tiny program, start to first output | 3.0 ms | ≤ 5.0 ms | PASS | release build, run as hd FILE.cwasm |
| size-startup-heap | peak heap, map: hd / Node | 0.57x | ≤ 2.00x | PASS | hd +7.9 MB, Node +13.9 MB over an empty program |
| size-startup-heap | peak heap, string-build: hd / Node | 0.13x | ≤ 2.00x | PASS | hd +2.5 MB, Node +19.8 MB over an empty program |
| host-call-overhead | Console println, per call | 3.2 µs | ≤ 1.0 µs | FAIL | 100000 calls; release build, run as hd FILE.cwasm |
| host-call-overhead | Fs read_text!, per call | 9.6 µs | ≤ 10 µs | PASS | 10000 calls; release build, run as hd FILE.cwasm |
| host-call-overhead | serde boundary (list_dir!), per call | 20 µs | ≤ 5.0 µs | FAIL | 10000 calls; release build, run as hd FILE.cwasm |
| suspension-overhead | await of a ready value, per await | 5.0 ns | ≤ 100 ns | PASS | 5.0 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | all! of two ready tasks, throughput | 10.5M/s | ≥ 1.0M/s | PASS | 190 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | race! of two ready tasks, throughput | 7.5M/s | ≥ 1.0M/s | PASS | 265 ns per iteration; release build, run as hd FILE.cwasm |
| serde-throughput | JSON encode, hd / Node MB/s | 0.19x | ≥ 0.50x | FAIL | median of 7 interleaved paired ratios; hd 86 MB/s (45488 B document), Node 456 MB/s; HD work 331 ms over 660 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| serde-throughput | JSON decode, hd / Node MB/s | 0.11x | ≥ 0.50x | FAIL | median of 7 interleaved paired ratios; hd 18 MB/s (45488 B document), Node 171 MB/s; HD work 500 ms over 210 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | string build, hd / Node MB/s | 6.56x | ≥ 0.50x | PASS | median of 7 interleaved paired ratios; hd 937 MB/s (1088890 B document), Node 143 MB/s; HD work 377 ms over 340 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | split, hd / Node MB/s | 1.45x | ≥ 0.50x | PASS | median of 7 interleaved paired ratios; hd 471 MB/s (1088890 B document), Node 327 MB/s; HD work 485 ms over 220 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | regex find_all, hd / Node MB/s | 0.46x | ≥ 0.50x | FAIL | median of 7 interleaved paired ratios; hd 48 MB/s (1088890 B document), Node 105 MB/s; HD work 536 ms over 25 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| dead-code | Wasm bytes per 1,000 lines | 7919 B | ≤ 10240 B | PASS | 57910 B at 1075 lines, 129192 B at 10076 lines; release build, run as hd FILE.wasm |
| dead-code | no unused std in the program | none | none | PASS | 48271 B either way; checked sizes, and import and export names |
| long-run-memory | RSS growth after warm-up, 1 min | 0.0 MB | ≤ 10.0 MB | PASS | 10254000 requests; RSS 25.6 MB after warm-up, 25.6 MB at the end; release build, run as hd FILE.cwasm |

## Correctness gate

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| conformance | pass rate, known failures excluded | 100.0% | ≥ 100.0% | PASS | 10049 of 10049 unlisted cases passed |
| conformance | listed known failures | 5 | ≤ 0 | FAIL | KNOWN_FAILURES.tsv |
| incremental-soundness | incremental equals clean, after each edit | 100.0% | ≥ 100.0% | PASS | 20 of 20 runs matched over 16 edits |

## Recent runs

- [2026-12-14T04](daily/2026-12-14T04.json)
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
