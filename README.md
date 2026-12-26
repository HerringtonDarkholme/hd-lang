# Daily goal metrics

Finished: 2026-12-26T04:27:55.252Z. Commit: 839156887b91481ddf8b7ca6982fd6f347ef5057.
Machine: ubuntu-latest, 4 CPUs (AMD EPYC 9V74 80-Core Processor).
Compiler: target/dist/hd.

291 passed, 20 failed, 18 n/a.

Timing movements of 10% or less are flagged as noise, not regressions.

## Changed since the previous run

- edit-latency: p50 check after a body edit: pass 33 ms → pass 45 ms
- edit-latency: p95 check after a body edit: pass 38 ms → pass 49 ms
- edit-latency: p50 check after a signature edit: fail 60 ms → fail 78 ms
- edit-latency: p95 check after a signature edit: pass 83 ms → pass 110 ms
- cold-check: median cold check, 10k lines: pass 386 ms → fail 5162 ms
- build-latency: num-hd dev cold: pass 2062 ms → pass 13444 ms
- build-latency: num-hd dev warm: pass 8 ms → pass 11 ms
- build-latency: num-hd dev edit: pass 271 ms → pass 530 ms
- test-latency: median edit-then-test: pass 190 ms → pass 169 ms
- test-latency: num-hd dev cold: pass 21637 ms → pass 42105 ms
- test-latency: num-hd dev warm: pass 6991 ms → pass 9348 ms
- test-latency: num-hd dev edit: pass 7896 ms → pass 10082 ms
- pathological: overlapping-from: time at 4x: pass 59 ms → pass 66 ms
- pathological: overlapping-from: peak RSS at 4x: pass 78.6 MB → pass 122.1 MB
- pathological: deep-blocks: time at 4x: pass 31 ms → pass 40 ms
- pathological: deep-blocks: peak RSS at 4x: pass 76.6 MB → pass 119.2 MB
- pathological: deep-parens: time at 4x: pass 26 ms → pass 36 ms
- pathological: deep-parens: peak RSS at 4x: pass 75.2 MB → pass 118.0 MB
- pathological: method-chain: time at 4x: pass 31 ms → pass 41 ms
- pathological: method-chain: peak RSS at 4x: pass 81.5 MB → pass 119.3 MB
- pathological: iterator-chain: time at 4x: pass 36 ms → pass 45 ms
- pathological: iterator-chain: peak RSS at 4x: pass 79.4 MB → pass 121.0 MB
- pathological: wide-list-literal: time at 4x: pass 113 ms → pass 129 ms
- pathological: wide-list-literal: peak RSS at 4x: pass 107.3 MB → pass 144.3 MB
- pathological: large-enum-match: time at 4x: pass 37 ms → pass 45 ms
- pathological: large-enum-match: peak RSS at 4x: pass 79.9 MB → pass 119.1 MB
- pathological: deep-generic: time at 4x: pass 28 ms → pass 38 ms
- pathological: deep-generic: peak RSS at 4x: pass 77.3 MB → pass 119.0 MB
- pathological: question-chain: time at 4x: pass 34 ms → pass 42 ms
- pathological: question-chain: peak RSS at 4x: pass 78.8 MB → pass 119.1 MB
- pathological: big-file: time at 4x: pass 201 ms → pass 279 ms
- pathological: big-file: peak RSS at 4x: pass 116.8 MB → pass 165.9 MB
- scale: dyn-values build: pass 4.00x → pass 8.14x
- scale: struct-chain-values build: pass 4.00x → pass 5.90x
- scale: interpolation build: pass 4.08x → pass 4.61x
- scale: call-nest build: pass 4.01x → pass 3.18x
- fmt: hd fmt, 10k lines: pass 181 ms → fail 237 ms
- check-cost: checked run time / unchecked run time: fail 2.17x → fail 2.63x
- resources: warm check, 10k lines: peak RSS: pass 34.4 MB → fail 52.6 MB
- resources: check --tests, num-hd, 2 workers, cold: pass 1131 ms, 157.4 MB → pass 6105 ms, 363.5 MB
- resources: check --tests, num-hd, 2 workers, warm: pass 16 ms, 30.0 MB → pass 19 ms, 52.6 MB
- resources: check --tests, num-hd, 2 workers, edit: pass 295 ms, 119.7 MB → pass 281 ms, 145.2 MB
- startup: hd --version: wall time: pass 3.0 ms → pass 2.0 ms
- startup: hd --version: CPU time: pass 1.0 ms → pass 1.5 ms
- startup: hd --version: peak RSS: fail 10.0 MB → pass 9.8 MB
- startup: hd check empty.hd, just written: wall time: pass 4.0 ms → pass 5.0 ms
- startup: hd check empty.hd, just written: CPU time: pass 2.0 ms → pass 4.5 ms
- startup: hd check empty.hd, just written: peak RSS: fail 23.9 MB → fail 40.0 MB
- startup: hd check empty.hd, settled: wall time: pass 3.0 ms → pass 6.0 ms
- startup: hd check empty.hd, settled: CPU time: pass 2.5 ms → pass 4.5 ms
- startup: hd check empty.hd, settled: peak RSS: fail 23.9 MB → fail 40.4 MB
- concurrency: same edits, p95 latency at N = 16 vs N = 1: fail 6.78x → pass 6.00x
- disk: toolchain, once per machine: pass 44.5 MB → pass 59.7 MB
- parallel-speedup: speedup, 50k lines, 4 threads on 2 cores vs 1: pass 2.07x → pass 2.35x
- cache-growth: cache size after 100 edits, cap 5 MB: fail 5.1 MB → fail 30.8 MB
- proptest-perf: property cases per second: pass 118k/s → fail 85k/s
- proptest-perf: time to shrink a known failure: pass 2.0 ms → pass 3.0 ms
- unit-test-perf: 1,000 unit tests, warm: pass 41 ms → pass 47 ms
- integration-test-perf: setup per integration test program: pass 1.0 ms → pass 1.5 ms
- host-call-overhead: Console println, per call: fail 1.5 µs → fail 3.0 µs
- host-call-overhead: Fs read_text!, per call: pass 3.4 µs → pass 8.8 µs
- host-call-overhead: serde boundary (list_dir!), per call: fail 7.9 µs → fail 16 µs
- suspension-overhead: await of a ready value, per await: pass 5.0 ns → n/a noise
- suspension-overhead: all! of two ready tasks, throughput: pass 20.0M/s → pass 14.8M/s
- suspension-overhead: race! of two ready tasks, throughput: pass 13.3M/s → pass 9.8M/s
- text-throughput: string build, hd / Node MB/s: pass 6.76x → pass 8.06x
- text-throughput: split, hd / Node MB/s: pass 2.01x → pass 1.51x
- conformance: listed known failures: pass 0 → fail 1

## Pillar 1

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| edit-latency | p50 check after a body edit | 45 ms | ≤ 50 ms | PASS | body edits in order (ms): 49, 46, 45, 44, 43, 53, 43, 44, 44, 45, 43, 47, 42, 45, 43, 43, 48, 48, 45, 49 |
| edit-latency | p95 check after a body edit | 49 ms | ≤ 200 ms | PASS | body edits in order (ms): 49, 46, 45, 44, 43, 53, 43, 44, 44, 45, 43, 47, 42, 45, 43, 43, 48, 48, 45, 49 |
| edit-latency | p50 check after a signature edit | 78 ms | ≤ 50 ms | FAIL | signature edits in order (ms): 110, 107, 111, 96, 94, 89, 96, 88, 83, 82, 72, 78, 71, 61, 59, 64, 62, 54, 56, 56 |
| edit-latency | p95 check after a signature edit | 110 ms | ≤ 200 ms | PASS | signature edits in order (ms): 110, 107, 111, 96, 94, 89, 96, 88, 83, 82, 72, 78, 71, 61, 59, 64, 62, 54, 56, 56 |
| cold-check | median cold check, 10k lines | 5162 ms | ≤ 1000 ms | FAIL |  |
| build-latency | num-hd dev cold | 13444 ms | successful completion | PASS | bench executable, two workers, wall time |
| build-latency | num-hd dev warm | 11 ms | successful completion | PASS | bench executable, two workers, wall time |
| build-latency | num-hd dev edit | 530 ms | successful completion | PASS | bench executable, two workers, wall time |
| test-latency | median edit-then-test | 169 ms | ≤ 300 ms | PASS |  |
| test-latency | num-hd dev cold | 42105 ms | successful completion | PASS | full workspace, 262 passed, two workers, wall time including execution |
| test-latency | num-hd dev warm | 9348 ms | successful completion | PASS | full workspace, 262 passed, two workers, wall time including execution |
| test-latency | num-hd dev edit | 10082 ms | successful completion | PASS | full workspace, 262 passed, two workers, wall time including execution |
| mistakes | programs with exactly one diagnostic | 100.0% | ≥ 95.0% | PASS | 67 of 67 |
| mistakes | one diagnostic with the expected code | 100.0% | ≥ 95.0% | PASS | 67 of 67 |
| mistakes | fix-it makes hd check pass | 53.7% | ≥ 80.0% | FAIL | 36 of 67 resolved; offer coverage 53.7% (36), first repair success 100.0% |
| mistakes | largest diagnostic text | 280 B | ≤ 240 B | FAIL | p50 140 B, p95 250 B, 3.62 first repairs/kB across 67 responses |
| mistakes | largest diagnostic JSON per program | 735 B | ≤ 240 B | FAIL | p50 303 B, p95 695 B, 1.65 first repairs/kB across 67 responses |
| answer-size | hd doc of a data type | 125 B | ≤ 1000 B | PASS |  |
| answer-size | hd doc of a payload enum | 167 B | ≤ 1000 B | PASS |  |
| answer-size | one failing hd test, text | 319 B | ≤ 800 B | PASS |  |
| answer-size | one failing test, JSON object | 139 B | ≤ 400 B | PASS |  |
| answer-size | one diagnostic, JSON object | 159 B | ≤ 600 B | PASS |  |
| determinism | inputs with byte-identical output | 8 of 8 | all identical | PASS |  |
| pathological | overlapping-from: time at 4x | 66 ms | ≤ 2000 ms | PASS |  |
| pathological | overlapping-from: peak RSS at 4x | 122.1 MB | ≤ 200.0 MB | PASS |  |
| pathological | overlapping-from: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 52.0 → 66.0 ms, start-up 39.0 ms |
| pathological | deep-blocks: time at 4x | 40 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-blocks: peak RSS at 4x | 119.2 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-blocks: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 39.0 → 40.0 ms, start-up 39.0 ms |
| pathological | deep-parens: time at 4x | 36 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-parens: peak RSS at 4x | 118.0 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-parens: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 38.0 → 36.0 ms, start-up 39.0 ms |
| pathological | method-chain: time at 4x | 41 ms | ≤ 2000 ms | PASS |  |
| pathological | method-chain: peak RSS at 4x | 119.3 MB | ≤ 200.0 MB | PASS |  |
| pathological | method-chain: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 38.0 → 41.0 ms, start-up 39.0 ms |
| pathological | iterator-chain: time at 4x | 45 ms | ≤ 2000 ms | PASS |  |
| pathological | iterator-chain: peak RSS at 4x | 121.0 MB | ≤ 200.0 MB | PASS |  |
| pathological | iterator-chain: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 42.0 → 45.0 ms, start-up 39.0 ms |
| pathological | wide-list-literal: time at 4x | 129 ms | ≤ 2000 ms | PASS |  |
| pathological | wide-list-literal: peak RSS at 4x | 144.3 MB | ≤ 200.0 MB | PASS |  |
| pathological | wide-list-literal: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 82.0 → 129.0 ms, start-up 39.0 ms |
| pathological | large-enum-match: time at 4x | 45 ms | ≤ 2000 ms | PASS |  |
| pathological | large-enum-match: peak RSS at 4x | 119.1 MB | ≤ 200.0 MB | PASS |  |
| pathological | large-enum-match: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 43.0 → 45.0 ms, start-up 39.0 ms |
| pathological | deep-generic: time at 4x | 38 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-generic: peak RSS at 4x | 119.0 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-generic: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 36.0 → 38.0 ms, start-up 39.0 ms |
| pathological | question-chain: time at 4x | 42 ms | ≤ 2000 ms | PASS |  |
| pathological | question-chain: peak RSS at 4x | 119.1 MB | ≤ 200.0 MB | PASS |  |
| pathological | question-chain: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 39.0 → 42.0 ms, start-up 39.0 ms |
| pathological | big-file: time at 4x | 279 ms | ≤ 2000 ms | PASS |  |
| pathological | big-file: peak RSS at 4x | 165.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | big-file: growth exponent | 1.02 | ≤ 1.30 | PASS | 2x→4x; 157.0 → 279.0 ms, start-up 39.0 ms |
| scale | fn-items check | 4.13x | ≤ 5x | PASS | hashes 120826 → 499080 (4.13x, limit 5.00x) |
| scale | fn-items fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 51000 → 204000 (4.00x, limit 5.00x) |
| scale | fn-items build | 4.13x | ≤ 5x | PASS | hashes 311873 → 1286831 (4.13x, limit 5.00x) |
| scale | bang-chain check | 4.13x | ≤ 5x | PASS | hashes 114012 → 471034 (4.13x, limit 5.00x) |
| scale | bang-chain fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 43000 → 172000 (4.00x, limit 5.00x) |
| scale | bang-chain build | 4.08x | ≤ 5x | PASS | hashes 320799 → 1310116 (4.08x, limit 5.00x) |
| scale | struct-items check | 4.16x | ≤ 5x | PASS | hashes 123605 → 514042 (4.16x, limit 5.00x) |
| scale | struct-items fmt | 4.02x | ≤ 5x | PASS | stage_fuel 81282691 → 326368715 (4.02x, limit 5.00x) |
| scale | struct-items build | 4.09x | ≤ 5x | PASS | stage_fuel 764809474 → 3125941210 (4.09x, limit 5.00x) |
| scale | enum-items check | 4.11x | ≤ 5x | PASS | hashes 340404 → 1397407 (4.11x, limit 5.00x) |
| scale | enum-items fmt | 4.02x | ≤ 5x | PASS | stage_fuel 211056481 → 848238369 (4.02x, limit 5.00x) |
| scale | enum-items build | 4.07x | ≤ 5x | PASS | hashes 863316 → 3517105 (4.07x, limit 5.00x) |
| scale | trait-items check | 4.03x | ≤ 5x | PASS | hashes 542716 → 2186197 (4.03x, limit 5.00x) |
| scale | trait-items fmt | 4.02x | ≤ 5x | PASS | stage_fuel 152958061 → 615197813 (4.02x, limit 5.00x) |
| scale | trait-items build | 4.07x | ≤ 5x | PASS | hashes 1144214 → 4658821 (4.07x, limit 5.00x) |
| scale | impl-methods check | 4.09x | ≤ 5x | PASS | hashes 213652 → 874172 (4.09x, limit 5.00x) |
| scale | impl-methods fmt | 4.01x | ≤ 5x | PASS | stage_fuel 75304560 → 302063369 (4.01x, limit 5.00x) |
| scale | impl-methods build | 4.09x | ≤ 5x | PASS | hashes 465797 → 1906272 (4.09x, limit 5.00x) |
| scale | traits-of-one-struct check | 4.05x | ≤ 5x | PASS | hashes 385055 → 1559903 (4.05x, limit 5.00x) |
| scale | traits-of-one-struct fmt | 4.02x | ≤ 5x | PASS | stage_fuel 107051497 → 430547150 (4.02x, limit 5.00x) |
| scale | traits-of-one-struct build | 4.10x | ≤ 5x | PASS | hashes 777969 → 3191475 (4.10x, limit 5.00x) |
| scale | impls-of-one-trait check | 4.11x | ≤ 5x | PASS | hashes 321320 → 1319923 (4.11x, limit 5.00x) |
| scale | impls-of-one-trait fmt | 4.02x | ≤ 5x | PASS | stage_fuel 110898658 → 445591988 (4.02x, limit 5.00x) |
| scale | impls-of-one-trait build | 4.07x | ≤ 5x | PASS | hashes 952182 → 3877473 (4.07x, limit 5.00x) |
| scale | operator-impls check | 4.09x | ≤ 5x | PASS | hashes 405011 → 1656719 (4.09x, limit 5.00x) |
| scale | operator-impls fmt | 4.01x | ≤ 5x | PASS | stage_fuel 172201710 → 691319757 (4.01x, limit 5.00x) |
| scale | operator-impls build | 4.08x | ≤ 5x | PASS | hashes 931346 → 3801150 (4.08x, limit 5.00x) |
| scale | derive-items check | 4.01x | ≤ 5x | PASS | hashes 3001684 → 12032897 (4.01x, limit 5.00x) |
| scale | derive-items fmt | 4.01x | ≤ 5x | PASS | stage_fuel 168811330 → 676689226 (4.01x, limit 5.00x) |
| scale | derive-items build | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | dyn-values check | 4.07x | ≤ 5x | PASS | hashes 538697 → 2191108 (4.07x, limit 5.00x) |
| scale | dyn-values fmt | 4.02x | ≤ 5x | PASS | stage_fuel 119663586 → 480665961 (4.02x, limit 5.00x) |
| scale | dyn-values build | 8.14x | ≤ 5x | PASS | known superlinear, #3400: stage_fuel 7235507939 → 58921482180 (8.14x, limit 5.00x) |
| scale | consts check | 4.20x | ≤ 5x | PASS | hashes 37382 → 156968 (4.20x, limit 5.00x) |
| scale | consts fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 30001 → 120001 (4.00x, limit 5.00x) |
| scale | consts build | 4.15x | ≤ 5x | PASS | hashes 105046 → 435624 (4.15x, limit 5.00x) |
| scale | local-items check | 4.07x | ≤ 5x | PASS | hashes 369062 → 1501751 (4.07x, limit 5.00x) |
| scale | local-items fmt | 4.02x | ≤ 5x | PASS | stage_fuel 163911679 → 658387684 (4.02x, limit 5.00x) |
| scale | local-items build | 4.07x | ≤ 5x | PASS | hashes 846056 → 3439826 (4.07x, limit 5.00x) |
| scale | syntax-items check | 4.00x | ≤ 5x | PASS | scope_probes 9500 → 38000 (4.00x, limit 5.00x) |
| scale | syntax-items fmt | 4.01x | ≤ 5x | PASS | stage_fuel 560953910 → 2251468077 (4.01x, limit 5.00x) |
| scale | syntax-items build | 4.00x | ≤ 5x | PASS | scope_probes 9500 → 38000 (4.00x, limit 5.00x) |
| scale | struct-chain check | 4.25x | ≤ 5x | PASS | hashes 59305 → 251994 (4.25x, limit 5.00x) |
| scale | struct-chain fmt | 4.03x | ≤ 5x | PASS | stage_fuel 25602668 → 103292846 (4.03x, limit 5.00x) |
| scale | struct-chain-values check | 4.09x | ≤ 5x | PASS | hashes 64746 → 265054 (4.09x, limit 5.00x) |
| scale | struct-chain-values fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 30800 → 123200 (4.00x, limit 5.00x) |
| scale | struct-chain-values build | 5.90x | ≤ 5x | PASS | known superlinear, #3401: stage_copied_bytes 1531901 → 9037327 (5.90x, limit 5.00x); hashes 203415 → 1178034 (5.79x, limit 5.00x); stage_fuel 425526912 → 2129616072 (5.00x, limit 5.00x) |
| scale | modules check | 4.10x | ≤ 5x | PASS | hashes 224217 → 919736 (4.10x, limit 5.00x) |
| scale | modules fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 76001 → 304001 (4.00x, limit 5.00x) |
| scale | modules build | 4.14x | ≤ 5x | PASS | hashes 441021 → 1824419 (4.14x, limit 5.00x) |
| scale | use-names check | 4.16x | ≤ 5x | PASS | hashes 102537 → 427023 (4.16x, limit 5.00x) |
| scale | use-names fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 74005 → 296005 (4.00x, limit 5.00x) |
| scale | use-names build | 4.13x | ≤ 5x | PASS | hashes 293788 → 1214774 (4.13x, limit 5.00x) |
| scale | generic-fns check | 4.14x | ≤ 5x | PASS | hashes 174053 → 719786 (4.14x, limit 5.00x) |
| scale | generic-fns fmt | 4.01x | ≤ 5x | PASS | stage_fuel 105533982 → 423115916 (4.01x, limit 5.00x) |
| scale | generic-fns build | 4.08x | ≤ 5x | PASS | hashes 567988 → 2318557 (4.08x, limit 5.00x) |
| scale | generic-params check | 4.20x | ≤ 5x | PASS | stage_fuel 4228609 → 17775121 (4.20x, limit 5.00x) |
| scale | generic-params fmt | 3.97x | ≤ 4.97x | PASS | stage_copied_bytes 6055 → 24055 (3.97x, limit 4.97x) |
| scale | generic-params build | 4.03x | ≤ 5x | PASS | stage_copied_bytes 45314 → 182484 (4.03x, limit 5.00x) |
| scale | param-bounds check | 4.10x | ≤ 5x | PASS | hashes 28121 → 115230 (4.10x, limit 5.00x) |
| scale | param-bounds fmt | 4.01x | ≤ 5x | PASS | stage_fuel 12657262 → 50789216 (4.01x, limit 5.00x) |
| scale | param-bounds build | 4.08x | ≤ 5x | PASS | stage_fuel 27792847 → 113459056 (4.08x, limit 5.00x) |
| scale | type-defaults check | 4.02x | ≤ 5x | PASS | stage_fuel 466411363 → 1875106491 (4.02x, limit 5.00x) |
| scale | type-defaults fmt | 4.02x | ≤ 5x | PASS | stage_fuel 208820119 → 839164720 (4.02x, limit 5.00x) |
| scale | type-defaults build | 4.05x | ≤ 5x | PASS | hashes 1364294 → 5518796 (4.05x, limit 5.00x) |
| scale | alias-chain check | 4.05x | ≤ 5x | PASS | hashes 33978 → 137455 (4.05x, limit 5.00x) |
| scale | alias-chain fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 18400 → 73600 (4.00x, limit 5.00x) |
| scale | alias-chain build | 4.02x | ≤ 5x | PASS | hashes 49760 → 200281 (4.02x, limit 5.00x) |
| scale | row-chain check | 4.13x | ≤ 5x | PASS | hashes 115446 → 476576 (4.13x, limit 5.00x) |
| scale | row-chain fmt | 4.01x | ≤ 5x | PASS | stage_fuel 74436202 → 298754019 (4.01x, limit 5.00x) |
| scale | row-chain build | 4.08x | ≤ 5x | PASS | hashes 376369 → 1535332 (4.08x, limit 5.00x) |
| scale | row-traits check | 4.01x | ≤ 5x | PASS | stage_fuel 30077608 → 120723527 (4.01x, limit 5.00x) |
| scale | row-traits fmt | 4.01x | ≤ 5x | PASS | stage_fuel 15238898 → 61114692 (4.01x, limit 5.00x) |
| scale | row-traits build | 4.01x | ≤ 5x | PASS | stage_fuel 30079473 → 120725392 (4.01x, limit 5.00x) |
| scale | closures check | 4.03x | ≤ 5x | PASS | hashes 137160 → 552318 (4.03x, limit 5.00x) |
| scale | closures fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 56000 → 224000 (4.00x, limit 5.00x) |
| scale | closures build | 4.03x | ≤ 5x | PASS | stage_fuel 969808621 → 3912658495 (4.03x, limit 5.00x) |
| scale | generic-local-fns check | 4.10x | ≤ 5x | PASS | hashes 157357 → 645752 (4.10x, limit 5.00x) |
| scale | generic-local-fns fmt | 4.01x | ≤ 5x | PASS | stage_fuel 100972676 → 404612597 (4.01x, limit 5.00x) |
| scale | generic-local-fns build | 4.05x | ≤ 5x | PASS | hashes 597183 → 2415687 (4.05x, limit 5.00x) |
| scale | let-statements check | 4.14x | ≤ 5x | PASS | hashes 30770 → 127267 (4.14x, limit 5.00x) |
| scale | let-statements fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 40000 → 160000 (4.00x, limit 5.00x) |
| scale | let-statements build | 4.41x | ≤ 5x | PASS | stage_fuel 310253786 → 1366870042 (4.41x, limit 5.00x) |
| scale | matches check | 4.02x | ≤ 5x | PASS | stage_fuel 41482203 → 166729920 (4.02x, limit 5.00x) |
| scale | matches fmt | 4.01x | ≤ 5x | PASS | stage_fuel 103111260 → 413089641 (4.01x, limit 5.00x) |
| scale | matches build | 4.03x | ≤ 5x | PASS | stage_fuel 1124274007 → 4529722408 (4.03x, limit 5.00x) |
| scale | enum-arms check | 4.25x | ≤ 5x | PASS | hashes 46671 → 198159 (4.25x, limit 5.00x) |
| scale | enum-arms fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 45000 → 180000 (4.00x, limit 5.00x) |
| scale | enum-arms build | 4.10x | ≤ 5x | PASS | hashes 106594 → 436866 (4.10x, limit 5.00x) |
| scale | tuple-patterns check | 4.06x | ≤ 5x | PASS | hashes 92881 → 377155 (4.06x, limit 5.00x) |
| scale | tuple-patterns fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 55000 → 220000 (4.00x, limit 5.00x) |
| scale | tuple-patterns build | 4.03x | ≤ 5x | PASS | hashes 190508 → 767547 (4.03x, limit 5.00x) |
| scale | range-patterns check | 4.09x | ≤ 5x | PASS | hashes 180858 → 739723 (4.09x, limit 5.00x) |
| scale | range-patterns fmt | 4.01x | ≤ 5x | PASS | stage_fuel 122375441 → 491015060 (4.01x, limit 5.00x) |
| scale | range-patterns build | 4.08x | ≤ 5x | PASS | hashes 496438 → 2024821 (4.08x, limit 5.00x) |
| scale | wide-struct check | 4.16x | ≤ 5x | PASS | hashes 39966 → 166370 (4.16x, limit 5.00x) |
| scale | wide-struct fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 54013 → 216013 (4.00x, limit 5.00x) |
| scale | wide-struct build | 4.10x | ≤ 5x | PASS | stage_fuel 299163783 → 1227305990 (4.10x, limit 5.00x) |
| scale | call-args check | 4.00x | ≤ 5x | PASS | stage_fuel 635053 → 2541340 (4.00x, limit 5.00x) |
| scale | call-args fmt | 3.97x | ≤ 4.97x | PASS | stage_copied_bytes 1615 → 6415 (3.97x, limit 4.97x) |
| scale | call-args build | 4.00x | ≤ 5x | PASS | lexed_bytes 400 → 1600 (4.00x, limit 5.00x) |
| scale | binary-chain check | 4.01x | ≤ 5x | PASS | stage_fuel 2260006 → 9070270 (4.01x, limit 5.00x) |
| scale | binary-chain fmt | 3.99x | ≤ 4.99x | PASS | stage_copied_bytes 8016 → 32016 (3.99x, limit 4.99x) |
| scale | binary-chain build | 4.41x | ≤ 5x | PASS | stage_fuel 68142658 → 300220985 (4.41x, limit 5.00x) |
| scale | interpolation check | 4.09x | ≤ 5x | PASS | stage_fuel 330651 → 1353209 (4.09x, limit 5.00x) |
| scale | interpolation fmt | 4.03x | ≤ 5x | PASS | stage_fuel 430442 → 1735873 (4.03x, limit 5.00x) |
| scale | interpolation build | 4.61x | ≤ 5x | PASS | stage_fuel 565069293 → 2605659711 (4.61x, limit 5.00x) |
| scale | list-literal check | 4.05x | ≤ 5x | PASS | stage_fuel 4482892 → 18136806 (4.05x, limit 5.00x) |
| scale | list-literal fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 12015 → 48015 (4.00x, limit 5.00x) |
| scale | list-literal build | 4.02x | ≤ 5x | PASS | stage_copied_bytes 601203 → 2419124 (4.02x, limit 5.00x) |
| scale | method-chain check | 4.03x | ≤ 5x | PASS | stage_fuel 5071736 → 20455977 (4.03x, limit 5.00x) |
| scale | method-chain fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 15991 → 63991 (4.00x, limit 5.00x) |
| scale | method-chain build | 4.00x | ≤ 5x | PASS | trait_lookup 500 → 2000 (4.00x, limit 5.00x) |
| scale | pipe-chain check | 4.01x | ≤ 5x | PASS | stage_fuel 2548497 → 10212347 (4.01x, limit 5.00x) |
| scale | pipe-chain fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 11000 → 44000 (4.00x, limit 5.00x) |
| scale | pipe-chain build | 4.00x | ≤ 5x | PASS | scope_probes 500 → 2000 (4.00x, limit 5.00x) |
| scale | question-chain check | 4.00x | ≤ 5x | PASS | stage_copied_bytes 103936 → 415748 (4.00x, limit 5.00x) |
| scale | question-chain fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 17000 → 68000 (4.00x, limit 5.00x) |
| scale | question-chain build | 4.00x | ≤ 5x | PASS | scope_probes 500 → 2000 (4.00x, limit 5.00x) |
| scale | if-nest check | 12.08x | ≤ 15.11x | PASS | lexed_bytes 1520 → 18368 (12.08x, limit 15.11x) |
| scale | if-nest fmt | 27.10x | ≤ 33.88x | PASS | stage_copied_bytes 3040 → 82384 (27.10x, limit 33.88x) |
| scale | if-nest build | 12.08x | ≤ 15.11x | PASS | lexed_bytes 1520 → 18368 (12.08x, limit 15.11x) |
| scale | block-nest check | 12.23x | ≤ 15.29x | PASS | lexed_bytes 2240 → 27392 (12.23x, limit 15.29x) |
| scale | block-nest fmt | 22.66x | ≤ 28.32x | PASS | stage_copied_bytes 4480 → 101500 (22.66x, limit 28.32x) |
| scale | block-nest build | 12.23x | ≤ 15.29x | PASS | lexed_bytes 2240 → 27392 (12.23x, limit 15.29x) |
| scale | for-nest check | 11.60x | ≤ 14.5x | PASS | lexed_bytes 1616 → 18752 (11.60x, limit 14.50x) |
| scale | for-nest fmt | 23.53x | ≤ 29.41x | PASS | stage_copied_bytes 3232 → 76036 (23.53x, limit 29.41x) |
| scale | for-nest build | 11.60x | ≤ 14.5x | PASS | lexed_bytes 1616 → 18752 (11.60x, limit 14.50x) |
| scale | while-nest check | 12.08x | ≤ 15.11x | PASS | lexed_bytes 1520 → 18368 (12.08x, limit 15.11x) |
| scale | while-nest fmt | 27.10x | ≤ 33.88x | PASS | stage_copied_bytes 3040 → 82384 (27.10x, limit 33.88x) |
| scale | while-nest build | 12.08x | ≤ 15.11x | PASS | lexed_bytes 1520 → 18368 (12.08x, limit 15.11x) |
| scale | match-nest check | 12.83x | ≤ 16.03x | PASS | lexed_bytes 4176 → 53568 (12.83x, limit 16.03x) |
| scale | match-nest fmt | 14.62x | ≤ 18.28x | PASS | stage_copied_bytes 10829 → 158333 (14.62x, limit 18.28x) |
| scale | match-nest build | 12.83x | ≤ 16.03x | PASS | lexed_bytes 4176 → 53568 (12.83x, limit 16.03x) |
| scale | closure-nest check | 9.16x | ≤ 11.45x | PASS | lexed_bytes 930 → 8520 (9.16x, limit 11.45x) |
| scale | closure-nest fmt | 15.25x | ≤ 19.07x | PASS | stage_copied_bytes 1816 → 27703 (15.25x, limit 19.07x) |
| scale | closure-nest build | 9.16x | ≤ 11.45x | PASS | lexed_bytes 930 → 8520 (9.16x, limit 11.45x) |
| scale | option-nest check | 4.19x | ≤ 5x | PASS | hashes 1813 → 7592 (4.19x, limit 5.00x) |
| scale | option-nest fmt | 25.04x | ≤ 31.3x | PASS | stage_copied_bytes 1505 → 37682 (25.04x, limit 31.30x) |
| scale | option-nest build | 4.07x | ≤ 5x | PASS | stage_copied_bytes 21371 → 86949 (4.07x, limit 5.00x) |
| scale | list-type-nest check | 4.11x | ≤ 5x | PASS | hashes 5953 → 24450 (4.11x, limit 5.00x) |
| scale | list-type-nest fmt | 88.21x | ≤ 110.26x | PASS | stage_copied_bytes 411 → 36254 (88.21x, limit 110.26x) |
| scale | list-type-nest build | 4.00x | ≤ 5x | PASS | stage_copied_bytes 1203045 → 4814376 (4.00x, limit 5.00x) |
| scale | generic-nest check | 4.30x | ≤ 5x | PASS | hashes 1139 → 4903 (4.30x, limit 5.00x) |
| scale | generic-nest fmt | 34.75x | ≤ 43.44x | PASS | stage_copied_bytes 112 → 3892 (34.75x, limit 43.44x) |
| scale | generic-nest build | 4.14x | ≤ 5x | PASS | stage_fuel 11229102 → 46486818 (4.14x, limit 5.00x) |
| scale | paren-nest check | 4.00x | ≤ 5x | PASS | stage_copied_bytes 1352 → 5408 (4.00x, limit 5.00x) |
| scale | paren-nest fmt | 123.21x | ≤ 154.02x | PASS | stage_copied_bytes 214 → 26368 (123.21x, limit 154.02x) |
| scale | paren-nest build | 4.01x | ≤ 5x | PASS | hashes 337 → 1353 (4.01x, limit 5.00x) |
| scale | arith-nest check | 4.00x | ≤ 5x | PASS | stage_copied_bytes 3152 → 12612 (4.00x, limit 5.00x) |
| scale | arith-nest fmt | 15.03x | ≤ 18.79x | PASS | stage_copied_bytes 2116 → 31808 (15.03x, limit 18.79x) |
| scale | arith-nest build | 4.05x | ≤ 5x | PASS | stage_copied_bytes 23859 → 96512 (4.05x, limit 5.00x) |
| scale | bool-nest check | 4.07x | ≤ 5x | PASS | stage_fuel 225855 → 920186 (4.07x, limit 5.00x) |
| scale | bool-nest fmt | 16.90x | ≤ 21.12x | PASS | stage_copied_bytes 1606 → 27136 (16.90x, limit 21.12x) |
| scale | bool-nest build | 4.09x | ≤ 5x | PASS | use_facts 420 → 1716 (4.09x, limit 5.00x) |
| scale | bit-nest check | 4.00x | ≤ 5x | PASS | lexed_bytes 512 → 2048 (4.00x, limit 5.00x) |
| scale | bit-nest fmt | 15.74x | ≤ 19.67x | PASS | stage_copied_bytes 11954 → 188114 (15.74x, limit 19.67x) |
| scale | bit-nest build | 4.07x | ≤ 5x | PASS | stage_copied_bytes 37878 → 154245 (4.07x, limit 5.00x) |
| scale | tuple-nest check | 4.04x | ≤ 5x | PASS | hashes 2034 → 8224 (4.04x, limit 5.00x) |
| scale | tuple-nest fmt | 42.95x | ≤ 53.69x | PASS | stage_copied_bytes 1855 → 79680 (42.95x, limit 53.69x) |
| scale | tuple-nest build | 4.00x | ≤ 5x | PASS | lexed_bytes 336 → 1344 (4.00x, limit 5.00x) |
| scale | tuple-nest-string check | 4.02x | ≤ 5x | PASS | hashes 2053 → 8245 (4.02x, limit 5.00x) |
| scale | tuple-nest-string fmt | 30.72x | ≤ 38.4x | PASS | stage_copied_bytes 2606 → 80064 (30.72x, limit 38.40x) |
| scale | tuple-nest-string build | 4.22x | ≤ 5x | PASS | stage_fuel 19628521 → 82875015 (4.22x, limit 5.00x) |
| scale | if-expr-nest check | 4.00x | ≤ 5x | PASS | stage_key_bytes 504 → 2016 (4.00x, limit 5.00x) |
| scale | if-expr-nest fmt | 20.42x | ≤ 25.53x | PASS | stage_copied_bytes 556 → 11356 (20.42x, limit 25.53x) |
| scale | if-expr-nest build | 4.00x | ≤ 5x | PASS | stage_key_bytes 504 → 2016 (4.00x, limit 5.00x) |
| scale | call-nest check | 4.01x | ≤ 5x | PASS | stage_copied_bytes 1396 → 5592 (4.01x, limit 5.00x) |
| scale | call-nest fmt | 137.50x | ≤ 171.88x | PASS | stage_copied_bytes 128 → 17600 (137.50x, limit 171.88x) |
| scale | call-nest build | 3.18x | ≤ 5x | PASS | hashes 1520 → 4834 (3.18x, limit 5.00x) |
| scale | index-nest check | 4.04x | ≤ 5x | PASS | hashes 3679 → 14880 (4.04x, limit 5.00x) |
| scale | index-nest fmt | 149.60x | ≤ 187x | PASS | stage_copied_bytes 128 → 19149 (149.60x, limit 187.00x) |
| scale | index-nest build | 4.08x | ≤ 5x | PASS | stage_fuel 10100256 → 41206582 (4.08x, limit 5.00x) |
| scale | fn-nest check | 10.74x | ≤ 13.42x | PASS | lexed_bytes 1824 → 19584 (10.74x, limit 13.42x) |
| scale | fn-nest fmt | 19.10x | ≤ 23.87x | PASS | stage_copied_bytes 3648 → 69672 (19.10x, limit 23.87x) |
| scale | fn-nest build | 10.74x | ≤ 13.42x | PASS | lexed_bytes 1824 → 19584 (10.74x, limit 13.42x) |
| scale | module-path-nest check | 11.49x | ≤ 14.36x | PASS | lexed_bytes 1231 → 14143 (11.49x, limit 14.36x) |
| scale | module-path-nest fmt | 11.35x | ≤ 14.42x | PASS | stage_copied_bytes 2547 → 28899 (11.35x, limit 14.42x) |
| scale | module-path-nest build | 11.49x | ≤ 14.36x | PASS | lexed_bytes 1231 → 14143 (11.49x, limit 14.36x) |
| scale | coverage: node kinds | 122/122 | 122/122 | PASS | exempt: Error |
| scale | coverage: node kinds repeated | 113/122 | reported | PASS | in no repeat shape: ReturnStmt, RangeExpr, LogicalOrExpr, LogicalAndExpr, BitwiseOrExpr, BitwiseXorExpr, BitwiseAndExpr, ShiftExpr, WhileExpr; exempt: Error |
| scale | coverage: node kinds nested | 59/122 | reported | PASS | in no nest shape: EnumDecl, TraitDecl, ImplDecl, TypeDecl, TestsBlock, Decorator, DefaultValue, ConstParameter, LifetimeParameter, BoundList, WhereClause, WhereBound, TypeDefault, ConstArgument, AssociatedTypeBinding, NamedArgument, EmbeddedField, EnumVariant, VariantSharedData, AssociatedTypeDecl, Derivation, DiscardStmt, BreakStmt, ContinueStmt, UsingStmt, ElseIfClause, MatchGuard, PipeExpr, RefExpr, DerefExpr, PowerExpr, TryExpr, SuspendExpr, PathExpr, TypeArgsExpr, TrailingCallExpr, PlaceholderExpr, MapExpr, MapEntry, SpreadExpr, ComprehensionExpr, ComprehensionFor, ComprehensionIf, ContextExpr, ContextEntry, Interpolation, LiteralPattern, NamedPattern, DataPattern, DataPatternField, SpreadPattern, RangePattern, DynType, ImplType, RefType, UnionType, ParenType, FunctionType, ProjectionType, ContextType, RestType, InferType, MarkerBound; exempt: Error |
| recheck-precision | modules rechecked, private body edit | 1 | ≤ 1 | PASS |  |
| recheck-precision | modules rechecked, public signature edit | 3 | ≤ 3 | PASS | m004 and its dependents |
| errors-per-run | semantic: 10 mistakes reported once | 10 of 10 | all, once | PASS | 0 reported twice or more; 0 on other lines |
| errors-per-run | mixed: 10 mistakes reported once | 10 of 10 | all, once | PASS | 0 reported twice or more; 0 on other lines |
| diag-location | diagnostics on the mistake's line | 98.5% | ≥ 95.0% | PASS | 66 of 67; misses: operator-line-break@9 |
| fixit-safety | fix-its that add no error | 100.0% | ≥ 100.0% | PASS | 48 of 48 alternatives safe, 48 clean |
| fmt | hd fmt, 10k lines | 237 ms | ≤ 200 ms | FAIL |  |
| fmt | second hd fmt changes nothing | no change | idempotent | PASS |  |
| check-cost | checked run time / unchecked run time | 2.63x | ≤ 1.30x | FAIL | median of 7 interleaved paired ratios; checked 301 ms, unchecked 115 ms |
| dev-speed | geomean dev / optimized | 2.38x | ≤ 4.00x | PASS | fib 0.98x (dev minus optimized -0.10 ms/run), sum 3.02x (dev minus optimized 14.83 ms/run), string-build 4.06x (dev minus optimized 10.10 ms/run), map 3.33x (dev minus optimized 8.53 ms/run), sort 1.89x (dev minus optimized 5.47 ms/run) |
| dev-speed | worst case dev / optimized | 4.06x | ≤ 10.00x | PASS | string-build |
| proptest-perf | property cases per second | 85k/s | ≥ 100k/s | FAIL | 6000 extra cases took 71 ms; hd test, median of 3 |
| proptest-perf | time to shrink a known failure | 3.0 ms | ≤ 1000 ms | PASS | seed 7, minimum price 1000, shrink=500 minus shrink=0, median of 3 |
| unit-test-perf | 1,000 unit tests, warm | 47 ms | ≤ 1000 ms | PASS |  |
| unit-test-perf | overhead per unit test | 33 µs | ≤ 1000 µs | PASS | 0 selected: 8.0 ms, 100 tests: 17 ms Timing change ≤10%: noise. |
| integration-test-perf | setup per integration test program | 1.5 ms | ≤ 20 ms | PASS | 0, 2, 10: 13.0, 18.0, 29.0 ms. Fitted startup 13.9 ms. |
| integration-test-perf | cost per doc test | 4.0 ms | ≤ 20 ms | PASS | 0, 2, 10: 12.0, 22.0, 53.0 ms. Fitted startup 12.9 ms. Timing change ≤10%: noise. |

## Pillar 2

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| resources | warm check, 10k lines: CPU time | 0.0 ms | ≤ 200 ms | PASS |  |
| resources | warm check, 10k lines: peak RSS | 52.6 MB | ≤ 50.0 MB | FAIL |  |
| resources | check, small, cold | 7.99 CPU-s, 444.5 MB | completes ≤ 30 s | PASS | wall 5040 ms |
| resources | check, small, warm | 0.00 CPU-s, 50.9 MB | completes ≤ 30 s | PASS | wall 8.0 ms |
| resources | test, small, cold | 17.57 CPU-s, 486.6 MB | completes ≤ 30 s | PASS | wall 11078 ms |
| resources | test, small, warm | 0.01 CPU-s, 70.4 MB | completes ≤ 30 s | PASS | wall 17 ms |
| resources | build, small, cold | 17.41 CPU-s, 501.6 MB | completes ≤ 30 s | PASS | wall 11045 ms |
| resources | build, small, warm | 0.00 CPU-s, 52.4 MB | completes ≤ 30 s | PASS | wall 9.0 ms |
| resources | check, 10k, cold | 8.22 CPU-s, 439.2 MB | completes ≤ 30 s | PASS | wall 5142 ms |
| resources | check, 10k, warm | 0.00 CPU-s, 52.6 MB | completes ≤ 30 s | PASS | wall 10 ms |
| resources | test, 10k, cold | 18.73 CPU-s, 527.8 MB | completes ≤ 30 s | PASS | wall 11874 ms |
| resources | test, 10k, warm | 0.06 CPU-s, 86.1 MB | completes ≤ 30 s | PASS | wall 43 ms |
| resources | build, 10k, cold | 18.54 CPU-s, 529.7 MB | completes ≤ 30 s | PASS | wall 11715 ms |
| resources | build, 10k, warm | 0.00 CPU-s, 54.4 MB | completes ≤ 30 s | PASS | wall 10 ms |
| resources | check, 50k, cold | 9.28 CPU-s, 429.5 MB | completes ≤ 150 s | PASS | wall 5697 ms |
| resources | check, 50k, warm | 0.01 CPU-s, 58.7 MB | completes ≤ 150 s | PASS | wall 13 ms |
| resources | test, 50k, cold | 23.47 CPU-s, 780.6 MB | completes ≤ 150 s | PASS | wall 14767 ms |
| resources | test, 50k, warm | 0.19 CPU-s, 141.3 MB | completes ≤ 150 s | PASS | wall 120 ms |
| resources | build, 50k, cold | 23.01 CPU-s, 803.3 MB | completes ≤ 150 s | PASS | wall 14383 ms |
| resources | build, 50k, warm | 0.01 CPU-s, 65.3 MB | completes ≤ 150 s | PASS | wall 17 ms |
| resources | check --tests, num-hd, 2 workers, cold | 6105 ms, 363.5 MB | completes ≤ 150 s | PASS | wall and peak RSS, median of 3 |
| resources | check --tests, num-hd, 2 workers, warm | 19 ms, 52.6 MB | completes ≤ 150 s | PASS | wall and peak RSS, median of 3 |
| resources | check --tests, num-hd, 2 workers, edit | 281 ms, 145.2 MB | completes ≤ 150 s | PASS | wall and peak RSS, median of 3 |
| long-session | RSS growth, REPL inputs 100 to 1000 | - | weekly | N/A | scheduled weekly on Sunday at 00 UTC |
| startup | hd --version: wall time | 2.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: CPU time | 1.5 ms | ≤ 20 ms | PASS | CPU per launch including shell overhead, 20 sequential invocations |
| startup | hd --version: peak RSS | 9.8 MB | ≤ 10.0 MB | PASS | peak resident set including shared pages |
| startup | hd check empty.hd, just written: wall time | 5.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: CPU time | 4.5 ms | ≤ 20 ms | PASS | CPU per launch including shell overhead, 20 sequential invocations |
| startup | hd check empty.hd, just written: peak RSS | 40.0 MB | ≤ 10.0 MB | FAIL | peak resident set including shared pages |
| startup | hd check empty.hd, settled: wall time | 6.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: CPU time | 4.5 ms | ≤ 20 ms | PASS | CPU per launch including shell overhead, 20 sequential invocations |
| startup | hd check empty.hd, settled: peak RSS | 40.4 MB | ≤ 10.0 MB | FAIL | peak resident set including shared pages |
| concurrency | same edits, p95 latency at N = 4 vs N = 1 | 1.96x | ≤ 1.50x | FAIL | same edits, 4 logical CPUs, p95 108 ms vs solo 55 ms, 37/s, CPU/completion 58 ms |
| concurrency | same edits, p95 latency at N = 16 vs N = 1 | 6.00x | ≤ 6.00x | PASS | same edits, 4 logical CPUs, p95 330 ms vs solo 55 ms, 48/s, CPU/completion 62 ms |
| concurrency | distinct edits, p95 latency at N = 4 vs N = 1 | 2.00x | ≤ 1.50x | FAIL | distinct edits, 4 logical CPUs, p95 110 ms vs solo 55 ms, 36/s, CPU/completion 68 ms |
| concurrency | distinct edits, p95 latency at N = 16 vs N = 1 | 7.00x | ≤ 6.00x | FAIL | distinct edits, 4 logical CPUs, p95 385 ms vs solo 55 ms, 41/s, CPU/completion 75 ms |
| disk | artifacts per worktree | 18011 B | ≤ 10.0 MB | PASS | 11 files, shared 72505059 B. Four trees: private 71822 B, shared 73583627 B, shared growth 1078568 B |
| disk | toolchain, once per machine | 59.7 MB | recorded, no target | PASS | toolchain files: /home/runner/work/hd-lang/hd-lang/target/dist/hd |
| parallel-speedup | speedup, 50k lines, 4 threads on 2 cores vs 1 | 2.35x | ≥ 1.20x | PASS | by --jobs |
| cache-contention | dependency cache, 8 concurrent fetches: no corruption | intact | no corruption | PASS |  |
| cache-contention | dependency cache, 8 concurrent fetches: fetched once | 360 B | one fetch | PASS | one check 360 pack bytes, 2 connections. Parallel: 2 connections |
| cache-contention | compilation cache, 8 concurrent checks: no corruption | intact | no corruption | PASS |  |
| cache-contention | compilation cache, 8 concurrent checks: modules checked | 9 | one cold check, zero warm | PASS | one cold check: 9.0 modules. Eight warm checks: 0.0. |
| cache-growth | cache size after 100 edits, cap 5 MB | 30.8 MB | ≤ 5.0 MB | FAIL | cap set by HD_CACHE_MAX_SIZE |
| io-per-check | source files read, warm check after one edit | 1 | ≤ 1 | PASS | 80 stat'ed; 79 source files; edited src/m039.hd |
| fetch-dedup | connections to the remote, 4 worktrees | 2 | = the first worktree's | PASS | first tree 2 connections, 360 pack bytes. Four trees 360 pack bytes. |

## Pillar 3

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| runtime | spectral-norm: Wasmtime / go | 0.96x | ≤ 1.50x | PASS | validated output, median of 3 fresh processes, hd 402 ms, go 417 ms. Sampled 2 of 24 matched workloads. |
| runtime | spectral-norm: Wasmtime / rust | 1.30x | ≤ 1.50x | PASS | validated output, median of 3 fresh processes, hd 402 ms, rust 310 ms. Sampled 2 of 24 matched workloads. |
| runtime | kostya-base64: Wasmtime / go | 0.30x | ≤ 1.50x | PASS | validated output, median of 3 fresh processes, hd 130 ms, go 439 ms. Sampled 2 of 24 matched workloads. |
| runtime | kostya-base64: Wasmtime / rust | 0.49x | ≤ 1.50x | PASS | validated output, median of 3 fresh processes, hd 130 ms, rust 263 ms. Sampled 2 of 24 matched workloads. |
| allocations | guest allocator calls per iteration | unknown | zero in loops, at most one in a chain | N/A | requires checked audit runtime event counters |
| size-startup-heap | tiny program, release Wasm size | 4983 B | ≤ 2048 B | FAIL | benchmarks: fib 4809 B, sum 4639 B, string-build 7802 B, map 8110 B, sort 12317 B |
| size-startup-heap | tiny program, start to first output | 2.0 ms | ≤ 5.0 ms | PASS | release build, run as hd FILE.cwasm |
| size-startup-heap | peak RSS above baseline, map: hd / Node | 0.50x | ≤ 2.00x | PASS | process RSS above empty program: hd 7.2 MB, Node 14.3 MB. Guest heap unavailable. |
| size-startup-heap | peak RSS above baseline, string-build: hd / Node | 0.11x | ≤ 2.00x | PASS | process RSS above empty program: hd 2.2 MB, Node 20.2 MB. Guest heap unavailable. |
| host-call-overhead | Console println, per call | 3.0 µs | ≤ 1.0 µs | FAIL | 100000 calls including I/O, less baseline; release build, run as hd FILE.cwasm |
| host-call-overhead | Fs read_text!, per call | 8.8 µs | ≤ 10 µs | PASS | 10000 calls including I/O, less baseline; release build, run as hd FILE.cwasm |
| host-call-overhead | serde boundary (list_dir!), per call | 16 µs | ≤ 5.0 µs | FAIL | 10000 calls including I/O, less baseline; release build, run as hd FILE.cwasm |
| suspension-overhead | await of a ready value, per await | noise | ≤ 100 ns | N/A | no positive median difference from the empty loop |
| suspension-overhead | all! of two ready tasks, throughput | 14.8M/s | ≥ 1.0M/s | PASS | 135 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | race! of two ready tasks, throughput | 9.8M/s | ≥ 1.0M/s | PASS | 205 ns per iteration; release build, run as hd FILE.cwasm |
| serde-throughput | JSON encode, hd / Node MB/s | 0.40x | ≥ 0.50x | FAIL | 7 paired ratios, p25 0.39x, p75 0.40x; hd 242 MB/s (45488 B document), Node 604 MB/s; HD work 451 ms over 2520 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| serde-throughput | JSON decode, hd / Node MB/s | 0.53x | ≥ 0.50x | PASS | 7 paired ratios, p25 0.53x, p75 0.54x; hd 124 MB/s (45488 B document), Node 232 MB/s; HD work 409 ms over 1170 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | string build, hd / Node MB/s | 8.06x | ≥ 0.50x | PASS | 7 paired ratios, p25 7.74x, p75 8.32x; hd 1483 MB/s (1088890 B document), Node 185 MB/s; HD work 392 ms over 560 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | split, hd / Node MB/s | 1.51x | ≥ 0.50x | PASS | 7 paired ratios, p25 1.50x, p75 1.52x; hd 568 MB/s (1088890 B document), Node 377 MB/s; HD work 494 ms over 270 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | regex find_all, hd / Node MB/s | 0.95x | ≥ 0.50x | PASS | 7 paired ratios, p25 0.94x, p75 0.95x; hd 118 MB/s (1088890 B document), Node 124 MB/s; HD work 530 ms over 60 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| dead-code | Wasm bytes per 1,000 lines | 8400 B | ≤ 10240 B | PASS | 15966 B at 1075 lines, 91577 B at 10076 lines; release build, run as hd FILE.wasm |
| dead-code | no unused std in the program | none | none | PASS | 920 B either way; checked sizes, and import and export names |
| long-run-memory | RSS growth after warm-up, 10 min | - | ≤ 10.0 MB | N/A | scheduled weekly on Sunday at 00 UTC |

## Correctness gate

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| conformance | node and wasmtime pass rate, known failures excluded | unknown | ≥ 100.0% | N/A | Missing or incomplete CI evidence for this commit |
| conformance | checked pass rate, known failures excluded | unknown | ≥ 100.0% | N/A | Missing or incomplete CI evidence for this commit |
| conformance | optimized pass rate, known failures excluded | unknown | ≥ 100.0% | N/A | Missing or incomplete CI evidence for this commit |
| conformance | checked optimized pass rate, known failures excluded | unknown | ≥ 100.0% | N/A | Missing or incomplete CI evidence for this commit |
| conformance | CLI pass rate, known failures excluded | unknown | ≥ 100.0% | N/A | Missing or incomplete CI evidence for this commit |
| conformance | listed known failures | 1 | ≤ 0 | FAIL | KNOWN_FAILURES.tsv |
| incremental-soundness | incremental equals clean, after each edit | 100.0% | ≥ 100.0% | PASS | 20 of 20 runs matched over 16 edits |

## Recent runs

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
- [2026-12-15T10](daily/2026-12-15T10.json)
- [2026-12-14T11](daily/2026-12-14T11.json)
- [2026-12-14T04](daily/2026-12-14T04.json)
