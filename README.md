# Daily goal metrics

Finished: 2026-12-26T17:56:08.537Z. Commit: c9c877a10654cad0e78e61098ee87d8db5bd61e8.
Machine: ubuntu-latest, 4 CPUs (AMD EPYC 7763 64-Core Processor).
Compiler: target/dist/hd.

267 passed, 21 failed, 17 n/a.

Timing movements of 10% or less are flagged as noise, not regressions.

## Changed since the previous run

- edit-latency: p50 check after a body edit: pass 45 ms → fail 58 ms
- edit-latency: p95 check after a body edit: pass 49 ms → pass 65 ms
- edit-latency: p50 check after a signature edit: fail 78 ms → fail 97 ms
- edit-latency: p95 check after a signature edit: pass 110 ms → pass 134 ms
- cold-check: median cold check, 10k lines: fail 5162 ms → fail 6855 ms
- build-latency: num-hd dev cold: pass 13444 ms → pass 19606 ms
- build-latency: num-hd dev warm: pass 11 ms → pass 14 ms
- test-latency: median edit-then-test: pass 169 ms → pass 220 ms
- test-latency: num-hd dev cold: pass 42105 ms → fail -
- pathological: overlapping-from: time at 4x: pass 66 ms → pass 133 ms
- pathological: method-chain: time at 4x: pass 41 ms → pass 47 ms
- pathological: iterator-chain: time at 4x: pass 45 ms → pass 68 ms
- pathological: wide-list-literal: growth exponent: n/a noise → pass 0.93
- pathological: large-enum-match: time at 4x: pass 45 ms → pass 53 ms
- pathological: question-chain: time at 4x: pass 42 ms → pass 53 ms
- pathological: big-file: time at 4x: pass 279 ms → pass 511 ms
- scale: fn-items check: pass 4.13x → pass 4.73x
- scale: bang-chain check: pass 4.13x → pass 4.71x
- scale: impl-methods check: pass 4.09x → pass 4.75x
- scale: traits-of-one-struct check: pass 4.05x → pass 4.64x
- scale: operator-impls check: pass 4.09x → pass 4.52x
- scale: dyn-values check: pass 4.07x → pass 4.53x
- scale: dyn-values build: pass 8.14x → pass 4.09x
- scale: local-items check: pass 4.07x → pass 4.56x
- scale: struct-chain-values build: pass 5.90x → pass 7.59x
- scale: use-names check: pass 4.16x → pass 4.59x
- scale: generic-fns check: pass 4.14x → pass 4.78x
- scale: alias-chain check: pass 4.05x → pass 8.96x
- scale: alias-chain build: pass 4.02x → pass 8.24x
- scale: row-chain check: pass 4.13x → pass 4.75x
- scale: range-patterns check: pass 4.09x → pass 4.75x
- scale: wide-struct build: pass 4.10x → pass 4.65x
- scale: generic-nest build: pass 4.14x → pass 4.96x
- fmt: hd fmt, 10k lines: fail 237 ms → fail 269 ms
- dev-speed: worst case dev / optimized: pass 4.06x → pass 3.56x
- startup: hd check empty.hd, just written: wall time: pass 5.0 ms → pass 7.0 ms
- startup: hd check empty.hd, just written: CPU time: pass 4.5 ms → pass 6.0 ms
- startup: hd check empty.hd, settled: wall time: pass 6.0 ms → pass 7.0 ms
- startup: hd check empty.hd, settled: CPU time: pass 4.5 ms → pass 5.5 ms
- concurrency: same edits, p95 latency at N = 4 vs N = 1: fail 1.96x → fail 1.68x
- proptest-perf: property cases per second: fail 85k/s → fail 75k/s
- proptest-perf: time to shrink a known failure: pass 3.0 ms → pass 5.0 ms
- unit-test-perf: 1,000 unit tests, warm: pass 47 ms → pass 56 ms
- unit-test-perf: overhead per unit test: pass 33 µs → pass 41 µs
- integration-test-perf: cost per doc test: pass 4.0 ms → pass 4.8 ms
- runtime: kostya-base64: Wasmtime / go: pass 0.30x → pass 0.26x
- size-startup-heap: tiny program, start to first output: pass 2.0 ms → pass 3.0 ms
- host-call-overhead: Console println, per call: fail 3.0 µs → fail 3.8 µs
- host-call-overhead: Fs read_text!, per call: pass 8.8 µs → pass 9.7 µs
- host-call-overhead: serde boundary (list_dir!), per call: fail 16 µs → fail 20 µs
- suspension-overhead: all! of two ready tasks, throughput: pass 14.8M/s → pass 13.3M/s
- suspension-overhead: race! of two ready tasks, throughput: pass 9.8M/s → pass 8.3M/s
- text-throughput: split, hd / Node MB/s: pass 1.51x → pass 1.69x
- conformance: listed known failures: fail 1 → pass 0

## Pillar 1

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| edit-latency | p50 check after a body edit | 58 ms | ≤ 50 ms | FAIL | body edits in order (ms): 57, 55, 59, 58, 55, 57, 58, 57, 55, 63, 55, 63, 65, 57, 59, 63, 59, 59, 68, 61 |
| edit-latency | p95 check after a body edit | 65 ms | ≤ 200 ms | PASS | body edits in order (ms): 57, 55, 59, 58, 55, 57, 58, 57, 55, 63, 55, 63, 65, 57, 59, 63, 59, 59, 68, 61 |
| edit-latency | p50 check after a signature edit | 97 ms | ≤ 50 ms | FAIL | signature edits in order (ms): 134, 134, 127, 117, 114, 117, 117, 101, 97, 100, 97, 91, 85, 89, 83, 83, 83, 82, 78, 72 |
| edit-latency | p95 check after a signature edit | 134 ms | ≤ 200 ms | PASS | signature edits in order (ms): 134, 134, 127, 117, 114, 117, 117, 101, 97, 100, 97, 91, 85, 89, 83, 83, 83, 82, 78, 72 |
| cold-check | median cold check, 10k lines | 6855 ms | ≤ 1000 ms | FAIL |  |
| build-latency | num-hd dev cold | 19606 ms | successful completion | PASS | bench executable, two workers, wall time |
| build-latency | num-hd dev warm | 14 ms | successful completion | PASS | bench executable, two workers, wall time |
| build-latency | num-hd dev edit | 479 ms | successful completion | PASS | bench executable, two workers, wall time Timing change ≤10%: noise. |
| test-latency | median edit-then-test | 220 ms | ≤ 300 ms | PASS |  |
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
| pathological | overlapping-from: time at 4x | 133 ms | ≤ 2000 ms | PASS |  |
| pathological | overlapping-from: peak RSS at 4x | 124.6 MB | ≤ 200.0 MB | PASS |  |
| pathological | overlapping-from: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 86.0 → 133.0 ms, start-up 38.0 ms |
| pathological | deep-blocks: time at 4x | 38 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | deep-blocks: peak RSS at 4x | 118.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-blocks: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 37.0 → 38.0 ms, start-up 38.0 ms |
| pathological | deep-parens: time at 4x | 36 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-parens: peak RSS at 4x | 118.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-parens: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 36.0 → 36.0 ms, start-up 38.0 ms |
| pathological | method-chain: time at 4x | 47 ms | ≤ 2000 ms | PASS |  |
| pathological | method-chain: peak RSS at 4x | 119.6 MB | ≤ 200.0 MB | PASS |  |
| pathological | method-chain: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 49.0 → 47.0 ms, start-up 38.0 ms |
| pathological | iterator-chain: time at 4x | 68 ms | ≤ 2000 ms | PASS |  |
| pathological | iterator-chain: peak RSS at 4x | 119.0 MB | ≤ 200.0 MB | PASS |  |
| pathological | iterator-chain: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 53.0 → 68.0 ms, start-up 38.0 ms |
| pathological | wide-list-literal: time at 4x | 139 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | wide-list-literal: peak RSS at 4x | 143.1 MB | ≤ 200.0 MB | PASS |  |
| pathological | wide-list-literal: growth exponent | 0.93 | ≤ 1.30 | PASS | 2x→4x; 91.0 → 139.0 ms, start-up 38.0 ms |
| pathological | large-enum-match: time at 4x | 53 ms | ≤ 2000 ms | PASS |  |
| pathological | large-enum-match: peak RSS at 4x | 119.0 MB | ≤ 200.0 MB | PASS |  |
| pathological | large-enum-match: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 44.0 → 53.0 ms, start-up 38.0 ms |
| pathological | deep-generic: time at 4x | 40 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | deep-generic: peak RSS at 4x | 118.5 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-generic: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 38.0 → 40.0 ms, start-up 38.0 ms |
| pathological | question-chain: time at 4x | 53 ms | ≤ 2000 ms | PASS |  |
| pathological | question-chain: peak RSS at 4x | 120.1 MB | ≤ 200.0 MB | PASS |  |
| pathological | question-chain: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 44.0 → 53.0 ms, start-up 38.0 ms |
| pathological | big-file: time at 4x | 511 ms | ≤ 2000 ms | PASS |  |
| pathological | big-file: peak RSS at 4x | 170.4 MB | ≤ 200.0 MB | PASS |  |
| pathological | big-file: growth exponent | 1.02 | ≤ 1.30 | PASS | 2x→4x; 271.0 → 511.0 ms, start-up 38.0 ms |
| scale | fn-items check | 4.73x | ≤ 5x | PASS | hashes 18835 → 89126 (4.73x, limit 5.00x) |
| scale | fn-items fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 51000 → 204000 (4.00x, limit 5.00x) |
| scale | fn-items build | 4.24x | ≤ 5x | PASS | hashes 143837 → 610291 (4.24x, limit 5.00x) |
| scale | bang-chain check | 4.71x | ≤ 5x | PASS | hashes 18769 → 88336 (4.71x, limit 5.00x) |
| scale | bang-chain fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 43000 → 172000 (4.00x, limit 5.00x) |
| scale | bang-chain build | 4.16x | ≤ 5x | PASS | hashes 163300 → 679795 (4.16x, limit 5.00x) |
| scale | struct-items check | 4.34x | ≤ 5x | PASS | hashes 73768 → 320471 (4.34x, limit 5.00x) |
| scale | struct-items fmt | 4.02x | ≤ 5x | PASS | stage_fuel 78652104 → 315845382 (4.02x, limit 5.00x) |
| scale | struct-items build | 4.26x | ≤ 5x | PASS | hashes 86794 → 369474 (4.26x, limit 5.00x) |
| scale | enum-items check | 4.52x | ≤ 5x | PASS | hashes 53784 → 243037 (4.52x, limit 5.00x) |
| scale | enum-items fmt | 4.02x | ≤ 5x | PASS | stage_fuel 206751668 → 831018099 (4.02x, limit 5.00x) |
| scale | enum-items build | 4.16x | ≤ 5x | PASS | hashes 347403 → 1446548 (4.16x, limit 5.00x) |
| scale | trait-items check | 4.40x | ≤ 5x | PASS | hashes 103709 → 456029 (4.40x, limit 5.00x) |
| scale | trait-items fmt | 4.02x | ≤ 5x | PASS | stage_fuel 149113223 → 599757467 (4.02x, limit 5.00x) |
| scale | trait-items build | 4.20x | ≤ 5x | PASS | hashes 513522 → 2157002 (4.20x, limit 5.00x) |
| scale | impl-methods check | 4.75x | ≤ 5x | PASS | hashes 19064 → 90645 (4.75x, limit 5.00x) |
| scale | impl-methods fmt | 4.01x | ≤ 5x | PASS | stage_fuel 73328545 → 294158060 (4.01x, limit 5.00x) |
| scale | impl-methods build | 4.19x | ≤ 5x | PASS | hashes 194868 → 815961 (4.19x, limit 5.00x) |
| scale | traits-of-one-struct check | 4.64x | ≤ 5x | PASS | hashes 69838 → 324002 (4.64x, limit 5.00x) |
| scale | traits-of-one-struct fmt | 4.02x | ≤ 5x | PASS | stage_fuel 104422459 → 420034333 (4.02x, limit 5.00x) |
| scale | traits-of-one-struct build | 4.24x | ≤ 5x | PASS | hashes 362670 → 1537145 (4.24x, limit 5.00x) |
| scale | impls-of-one-trait check | 4.50x | ≤ 5x | PASS | hashes 61616 → 277202 (4.50x, limit 5.00x) |
| scale | impls-of-one-trait fmt | 4.02x | ≤ 5x | PASS | stage_fuel 108106972 → 434422959 (4.02x, limit 5.00x) |
| scale | impls-of-one-trait build | 4.11x | ≤ 5x | PASS | hashes 510495 → 2096338 (4.11x, limit 5.00x) |
| scale | operator-impls check | 4.52x | ≤ 5x | PASS | hashes 61920 → 279682 (4.52x, limit 5.00x) |
| scale | operator-impls fmt | 4.01x | ≤ 5x | PASS | stage_fuel 167608856 → 672881639 (4.01x, limit 5.00x) |
| scale | operator-impls build | 4.18x | ≤ 5x | PASS | hashes 375730 → 1568776 (4.18x, limit 5.00x) |
| scale | derive-items check | 4.19x | ≤ 5x | PASS | hashes 179632 → 753319 (4.19x, limit 5.00x) |
| scale | derive-items fmt | 4.01x | ≤ 5x | PASS | stage_fuel 163868877 → 656848734 (4.01x, limit 5.00x) |
| scale | derive-items build | 4.00x | ≤ 5x | PASS | item_decodes 8500 → 34000 (4.00x, limit 5.00x) |
| scale | dyn-values check | 4.53x | ≤ 5x | PASS | hashes 59947 → 271564 (4.53x, limit 5.00x) |
| scale | dyn-values fmt | 4.02x | ≤ 5x | PASS | stage_fuel 116570740 → 468292755 (4.02x, limit 5.00x) |
| scale | dyn-values build | 4.09x | ≤ 5x | PASS | stage_fuel 5601394538 → 22924898301 (4.09x, limit 5.00x) |
| scale | consts check | 4.22x | ≤ 5x | PASS | hashes 25713 → 108406 (4.22x, limit 5.00x) |
| scale | consts fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 30001 → 120001 (4.00x, limit 5.00x) |
| scale | consts build | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | local-items check | 4.56x | ≤ 5x | PASS | hashes 30488 → 139038 (4.56x, limit 5.00x) |
| scale | local-items fmt | 4.02x | ≤ 5x | PASS | stage_fuel 159904121 → 642294584 (4.02x, limit 5.00x) |
| scale | local-items build | 4.14x | ≤ 5x | PASS | hashes 314385 → 1300526 (4.14x, limit 5.00x) |
| scale | syntax-items check | 4.15x | ≤ 5x | PASS | hashes 209791 → 870522 (4.15x, limit 5.00x) |
| scale | syntax-items fmt | 4.01x | ≤ 5x | PASS | stage_fuel 545749503 → 2190877574 (4.01x, limit 5.00x) |
| scale | syntax-items build | 4.00x | ≤ 5x | PASS | item_decodes 5700 → 22800 (4.00x, limit 5.00x) |
| scale | struct-chain check | 4.67x | ≤ 5x | PASS | hashes 17093 → 79769 (4.67x, limit 5.00x) |
| scale | struct-chain fmt | 4.04x | ≤ 5x | PASS | stage_fuel 24895350 → 100458746 (4.04x, limit 5.00x) |
| scale | struct-chain-values check | 4.49x | ≤ 5x | PASS | hashes 9735 → 43671 (4.49x, limit 5.00x) |
| scale | struct-chain-values fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 30800 → 123200 (4.00x, limit 5.00x) |
| scale | struct-chain-values build | 7.59x | ≤ 5x | PASS | known superlinear, #3401: hashes 118755 → 901061 (7.59x, limit 5.00x); stage_copied_bytes 2019377 → 11227173 (5.56x, limit 5.00x) |
| scale | modules check | 4.15x | ≤ 5x | PASS | hashes 146861 → 609448 (4.15x, limit 5.00x) |
| scale | modules fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 76001 → 304001 (4.00x, limit 5.00x) |
| scale | modules build | 4.20x | ≤ 5x | PASS | hashes 304657 → 1280303 (4.20x, limit 5.00x) |
| scale | use-names check | 4.59x | ≤ 5x | PASS | hashes 27892 → 128000 (4.59x, limit 5.00x) |
| scale | use-names fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 74005 → 296005 (4.00x, limit 5.00x) |
| scale | use-names build | 4.24x | ≤ 5x | PASS | hashes 153087 → 649440 (4.24x, limit 5.00x) |
| scale | generic-fns check | 4.78x | ≤ 5x | PASS | hashes 26051 → 124593 (4.78x, limit 5.00x) |
| scale | generic-fns fmt | 4.01x | ≤ 5x | PASS | stage_fuel 102974989 → 412872398 (4.01x, limit 5.00x) |
| scale | generic-fns build | 4.16x | ≤ 5x | PASS | hashes 280692 → 1167520 (4.16x, limit 5.00x) |
| scale | generic-params check | 4.04x | ≤ 5x | PASS | hashes 1560 → 6296 (4.04x, limit 5.00x) |
| scale | generic-params fmt | 3.97x | ≤ 4.97x | PASS | stage_copied_bytes 6055 → 24055 (3.97x, limit 4.97x) |
| scale | generic-params build | 4.04x | ≤ 5x | PASS | hashes 7461 → 30153 (4.04x, limit 5.00x) |
| scale | param-bounds check | 4.25x | ≤ 5x | PASS | hashes 6304 → 26762 (4.25x, limit 5.00x) |
| scale | param-bounds fmt | 4.01x | ≤ 5x | PASS | stage_fuel 12318283 → 49434713 (4.01x, limit 5.00x) |
| scale | param-bounds build | 4.24x | ≤ 5x | PASS | hashes 7137 → 30240 (4.24x, limit 5.00x) |
| scale | type-defaults check | 4.32x | ≤ 5x | PASS | hashes 104034 → 449812 (4.32x, limit 5.00x) |
| scale | type-defaults fmt | 4.02x | ≤ 5x | PASS | stage_fuel 203700207 → 818694385 (4.02x, limit 5.00x) |
| scale | type-defaults build | 4.10x | ≤ 5x | PASS | hashes 578607 → 2372492 (4.10x, limit 5.00x) |
| scale | alias-chain check | 8.96x | ≤ 5x | PASS | accepted superlinear, types.limit.type-size: stage_fuel 172658901 → 1547212472 (8.96x, limit 5.00x) |
| scale | alias-chain fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 18400 → 73600 (4.00x, limit 5.00x) |
| scale | alias-chain build | 8.24x | ≤ 5x | PASS | accepted superlinear, types.limit.type-size: stage_fuel 202375621 → 1666867536 (8.24x, limit 5.00x) |
| scale | row-chain check | 4.75x | ≤ 5x | PASS | hashes 16978 → 80727 (4.75x, limit 5.00x) |
| scale | row-chain fmt | 4.01x | ≤ 5x | PASS | stage_fuel 72415607 → 290673695 (4.01x, limit 5.00x) |
| scale | row-chain build | 4.13x | ≤ 5x | PASS | hashes 220141 → 909361 (4.13x, limit 5.00x) |
| scale | row-traits check | 4.13x | ≤ 5x | PASS | hashes 6134 → 25317 (4.13x, limit 5.00x) |
| scale | row-traits fmt | 4.01x | ≤ 5x | PASS | stage_fuel 14891265 → 59719949 (4.01x, limit 5.00x) |
| scale | row-traits build | 4.10x | ≤ 5x | PASS | hashes 6858 → 28102 (4.10x, limit 5.00x) |
| scale | closures check | 4.11x | ≤ 5x | PASS | stage_copied_bytes 1670903 → 6872133 (4.11x, limit 5.00x) |
| scale | closures fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 56000 → 224000 (4.00x, limit 5.00x) |
| scale | closures build | 4.10x | ≤ 5x | PASS | hashes 96619 → 396453 (4.10x, limit 5.00x) |
| scale | generic-local-fns check | 4.47x | ≤ 5x | PASS | hashes 61243 → 273688 (4.47x, limit 5.00x) |
| scale | generic-local-fns fmt | 4.01x | ≤ 5x | PASS | stage_fuel 98405188 → 394341165 (4.01x, limit 5.00x) |
| scale | generic-local-fns build | 4.00x | ≤ 5x | PASS | item_decodes 500 → 2000 (4.00x, limit 5.00x) |
| scale | let-statements check | 4.03x | ≤ 5x | PASS | stage_copied_bytes 928930 → 3744354 (4.03x, limit 5.00x) |
| scale | let-statements fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 40000 → 160000 (4.00x, limit 5.00x) |
| scale | let-statements build | 4.44x | ≤ 5x | PASS | hashes 11619 → 51532 (4.44x, limit 5.00x) |
| scale | matches check | 4.05x | ≤ 5x | PASS | stage_copied_bytes 657112 → 2658814 (4.05x, limit 5.00x) |
| scale | matches fmt | 4.01x | ≤ 5x | PASS | stage_fuel 100359744 → 402085396 (4.01x, limit 5.00x) |
| scale | matches build | 4.02x | ≤ 5x | PASS | stage_fuel 1256705514 → 5054229315 (4.02x, limit 5.00x) |
| scale | enum-arms check | 4.36x | ≤ 5x | PASS | hashes 42154 → 183886 (4.36x, limit 5.00x) |
| scale | enum-arms fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 45000 → 180000 (4.00x, limit 5.00x) |
| scale | enum-arms build | 4.45x | ≤ 5x | PASS | hashes 20368 → 90707 (4.45x, limit 5.00x) |
| scale | tuple-patterns check | 4.23x | ≤ 5x | PASS | stage_copied_bytes 1426507 → 6040583 (4.23x, limit 5.00x) |
| scale | tuple-patterns fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 55000 → 220000 (4.00x, limit 5.00x) |
| scale | tuple-patterns build | 4.25x | ≤ 5x | PASS | hashes 23891 → 101646 (4.25x, limit 5.00x) |
| scale | range-patterns check | 4.75x | ≤ 5x | PASS | hashes 18859 → 89618 (4.75x, limit 5.00x) |
| scale | range-patterns fmt | 4.01x | ≤ 5x | PASS | stage_fuel 119589939 → 479869584 (4.01x, limit 5.00x) |
| scale | range-patterns build | 4.22x | ≤ 5x | PASS | hashes 158852 → 670351 (4.22x, limit 5.00x) |
| scale | wide-struct check | 4.35x | ≤ 5x | PASS | hashes 20923 → 90947 (4.35x, limit 5.00x) |
| scale | wide-struct fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 54013 → 216013 (4.00x, limit 5.00x) |
| scale | wide-struct build | 4.65x | ≤ 5x | PASS | hashes 9276 → 43138 (4.65x, limit 5.00x) |
| scale | call-args check | 4.12x | ≤ 5x | PASS | stage_copied_bytes 12403 → 51119 (4.12x, limit 5.00x) |
| scale | call-args fmt | 3.97x | ≤ 4.97x | PASS | stage_copied_bytes 1615 → 6415 (3.97x, limit 4.97x) |
| scale | call-args build | 4.00x | ≤ 5x | PASS | lexed_bytes 400 → 1600 (4.00x, limit 5.00x) |
| scale | binary-chain check | 4.12x | ≤ 5x | PASS | stage_copied_bytes 40054 → 164930 (4.12x, limit 5.00x) |
| scale | binary-chain fmt | 3.99x | ≤ 4.99x | PASS | stage_copied_bytes 8016 → 32016 (3.99x, limit 4.99x) |
| scale | binary-chain build | 4.38x | ≤ 5x | PASS | stage_fuel 74570595 → 326566618 (4.38x, limit 5.00x) |
| scale | interpolation check | 4.10x | ≤ 5x | PASS | stage_copied_bytes 94684 → 387754 (4.10x, limit 5.00x) |
| scale | interpolation fmt | 4.04x | ≤ 5x | PASS | stage_fuel 379706 → 1533831 (4.04x, limit 5.00x) |
| scale | interpolation build | 4.56x | ≤ 5x | PASS | stage_fuel 621705929 → 2833121083 (4.56x, limit 5.00x) |
| scale | list-literal check | 4.05x | ≤ 5x | PASS | stage_copied_bytes 72022 → 291586 (4.05x, limit 5.00x) |
| scale | list-literal fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 12015 → 48015 (4.00x, limit 5.00x) |
| scale | list-literal build | 4.01x | ≤ 5x | PASS | stage_copied_bytes 565791 → 2270356 (4.01x, limit 5.00x) |
| scale | method-chain check | 4.05x | ≤ 5x | PASS | stage_copied_bytes 68025 → 275773 (4.05x, limit 5.00x) |
| scale | method-chain fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 15991 → 63991 (4.00x, limit 5.00x) |
| scale | method-chain build | 4.00x | ≤ 5x | PASS | lexed_bytes 8000 → 32000 (4.00x, limit 5.00x) |
| scale | pipe-chain check | 4.07x | ≤ 5x | PASS | stage_copied_bytes 38198 → 155574 (4.07x, limit 5.00x) |
| scale | pipe-chain fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 11000 → 44000 (4.00x, limit 5.00x) |
| scale | pipe-chain build | 4.00x | ≤ 5x | PASS | lexed_bytes 3500 → 14000 (4.00x, limit 5.00x) |
| scale | question-chain check | 4.02x | ≤ 5x | PASS | stage_copied_bytes 180973 → 728285 (4.02x, limit 5.00x) |
| scale | question-chain fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 17000 → 68000 (4.00x, limit 5.00x) |
| scale | question-chain build | 4.00x | ≤ 5x | PASS | lexed_bytes 8500 → 34000 (4.00x, limit 5.00x) |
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
| scale | option-nest check | 4.27x | ≤ 5x | PASS | stage_copied_bytes 4510 → 19262 (4.27x, limit 5.00x) |
| scale | option-nest fmt | 25.04x | ≤ 31.3x | PASS | stage_copied_bytes 1505 → 37682 (25.04x, limit 31.30x) |
| scale | option-nest build | 4.31x | ≤ 5x | PASS | hashes 1007 → 4342 (4.31x, limit 5.00x) |
| scale | list-type-nest check | 4.11x | ≤ 5x | PASS | stage_copied_bytes 3796 → 15604 (4.11x, limit 5.00x) |
| scale | list-type-nest fmt | 88.21x | ≤ 110.26x | PASS | stage_copied_bytes 411 → 36254 (88.21x, limit 110.26x) |
| scale | list-type-nest build | 4.05x | ≤ 5x | PASS | stage_copies 1056 → 4273 (4.05x, limit 5.00x) |
| scale | generic-nest check | 3.98x | ≤ 5x | PASS | stage_fuel 1174733 → 4673090 (3.98x, limit 5.00x) |
| scale | generic-nest fmt | 34.75x | ≤ 43.44x | PASS | stage_copied_bytes 112 → 3892 (34.75x, limit 43.44x) |
| scale | generic-nest build | 4.96x | ≤ 5x | PASS | hashes 2560 → 12707 (4.96x, limit 5.00x) |
| scale | paren-nest check | 4.00x | ≤ 5x | PASS | stage_copied_bytes 1752 → 7008 (4.00x, limit 5.00x) |
| scale | paren-nest fmt | 123.21x | ≤ 154.02x | PASS | stage_copied_bytes 214 → 26368 (123.21x, limit 154.02x) |
| scale | paren-nest build | 4.09x | ≤ 5x | PASS | stage_fuel 2385094 → 9749902 (4.09x, limit 5.00x) |
| scale | arith-nest check | 4.23x | ≤ 5x | PASS | stage_copied_bytes 4272 → 18050 (4.23x, limit 5.00x) |
| scale | arith-nest fmt | 15.03x | ≤ 18.79x | PASS | stage_copied_bytes 2116 → 31808 (15.03x, limit 18.79x) |
| scale | arith-nest build | 4.07x | ≤ 5x | PASS | stage_copied_bytes 25667 → 104518 (4.07x, limit 5.00x) |
| scale | bool-nest check | 4.19x | ≤ 5x | PASS | stage_copied_bytes 3208 → 13430 (4.19x, limit 5.00x) |
| scale | bool-nest fmt | 16.90x | ≤ 21.12x | PASS | stage_copied_bytes 1606 → 27136 (16.90x, limit 21.12x) |
| scale | bool-nest build | 4.10x | ≤ 5x | PASS | stage_copied_bytes 16048 → 65791 (4.10x, limit 5.00x) |
| scale | bit-nest check | 4.29x | ≤ 5x | PASS | stage_copied_bytes 8691 → 37307 (4.29x, limit 5.00x) |
| scale | bit-nest fmt | 15.74x | ≤ 19.67x | PASS | stage_copied_bytes 11954 → 188114 (15.74x, limit 19.67x) |
| scale | bit-nest build | 4.11x | ≤ 5x | PASS | stage_copied_bytes 41279 → 169680 (4.11x, limit 5.00x) |
| scale | tuple-nest check | 4.18x | ≤ 5x | PASS | stage_copied_bytes 5086 → 21278 (4.18x, limit 5.00x) |
| scale | tuple-nest fmt | 42.95x | ≤ 53.69x | PASS | stage_copied_bytes 1855 → 79680 (42.95x, limit 53.69x) |
| scale | tuple-nest build | 4.23x | ≤ 5x | PASS | hashes 1432 → 6055 (4.23x, limit 5.00x) |
| scale | tuple-nest-string check | 4.18x | ≤ 5x | PASS | stage_copied_bytes 5118 → 21400 (4.18x, limit 5.00x) |
| scale | tuple-nest-string fmt | 30.72x | ≤ 38.4x | PASS | stage_copied_bytes 2606 → 80064 (30.72x, limit 38.40x) |
| scale | tuple-nest-string build | 4.00x | ≤ 5x | PASS | lexed_bytes 384 → 1536 (4.00x, limit 5.00x) |
| scale | if-expr-nest check | 4.05x | ≤ 5x | PASS | stage_copied_bytes 2921 → 11835 (4.05x, limit 5.00x) |
| scale | if-expr-nest fmt | 20.42x | ≤ 25.53x | PASS | stage_copied_bytes 556 → 11356 (20.42x, limit 25.53x) |
| scale | if-expr-nest build | 4.00x | ≤ 5x | PASS | stage_key_bytes 336 → 1344 (4.00x, limit 5.00x) |
| scale | call-nest check | 3.95x | ≤ 5x | PASS | stage_copied_bytes 1734 → 6852 (3.95x, limit 5.00x) |
| scale | call-nest fmt | 137.50x | ≤ 171.88x | PASS | stage_copied_bytes 128 → 17600 (137.50x, limit 171.88x) |
| scale | call-nest build | 2.89x | ≤ 5x | PASS | stage_fuel 5603820 → 16206414 (2.89x, limit 5.00x) |
| scale | index-nest check | 4.22x | ≤ 5x | PASS | stage_copied_bytes 2478 → 10446 (4.22x, limit 5.00x) |
| scale | index-nest fmt | 149.60x | ≤ 187x | PASS | stage_copied_bytes 128 → 19149 (149.60x, limit 187.00x) |
| scale | index-nest build | 4.04x | ≤ 5x | PASS | stage_copied_bytes 26852 → 108451 (4.04x, limit 5.00x) |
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
| fmt | hd fmt, 10k lines | 269 ms | ≤ 200 ms | FAIL |  |
| fmt | second hd fmt changes nothing | no change | idempotent | PASS |  |
| check-cost | checked run time / unchecked run time | 2.59x | ≤ 1.30x | FAIL | median of 7 interleaved paired ratios; checked 333 ms, unchecked 128 ms |
| dev-speed | geomean dev / optimized | 2.21x | ≤ 4.00x | PASS | fib 0.99x (dev minus optimized -0.07 ms/run), sum 2.52x (dev minus optimized 14.47 ms/run), string-build 3.56x (dev minus optimized 11.33 ms/run), map 3.11x (dev minus optimized 11.60 ms/run), sort 1.92x (dev minus optimized 7.27 ms/run) |
| dev-speed | worst case dev / optimized | 3.56x | ≤ 10.00x | PASS | string-build |
| proptest-perf | property cases per second | 75k/s | ≥ 100k/s | FAIL | 6000 extra cases took 80 ms; hd test, median of 3 |
| proptest-perf | time to shrink a known failure | 5.0 ms | ≤ 1000 ms | PASS | seed 7, minimum price 1000, shrink=500 minus shrink=0, median of 3 |
| unit-test-perf | 1,000 unit tests, warm | 56 ms | ≤ 1000 ms | PASS |  |
| unit-test-perf | overhead per unit test | 41 µs | ≤ 1000 µs | PASS | 0 selected: 11 ms, 100 tests: 19 ms |
| integration-test-perf | setup per integration test program | 1.5 ms | ≤ 20 ms | PASS | 0, 2, 10: 16.0, 24.0, 33.0 ms. Fitted startup 18.2 ms. |
| integration-test-perf | cost per doc test | 4.8 ms | ≤ 20 ms | PASS | 0, 2, 10: 15.0, 26.0, 63.0 ms. Fitted startup 15.7 ms. |

## Pillar 2

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| resources | script | - | completes | FAIL | num-hd cold exited 101: error: fft/tests/axes.hd:45:16: ambiguous-type: a type argument has several instantiations through its bound; write it explicitly &#124; error: fft/tests/axes.hd:46:16: ambiguous-type: a type argument has several instantiations through its bound; write it explicitly |
| long-session | RSS growth, REPL inputs 100 to 1000 | - | weekly | N/A | scheduled weekly on Sunday at 00 UTC |
| startup | hd --version: wall time | 2.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: CPU time | 1.5 ms | ≤ 20 ms | PASS | CPU per launch including shell overhead, 20 sequential invocations |
| startup | hd --version: peak RSS | 9.2 MB | ≤ 10.0 MB | PASS | peak resident set including shared pages |
| startup | hd check empty.hd, just written: wall time | 7.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: CPU time | 6.0 ms | ≤ 20 ms | PASS | CPU per launch including shell overhead, 20 sequential invocations |
| startup | hd check empty.hd, just written: peak RSS | 43.8 MB | ≤ 10.0 MB | FAIL | peak resident set including shared pages |
| startup | hd check empty.hd, settled: wall time | 7.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: CPU time | 5.5 ms | ≤ 20 ms | PASS | CPU per launch including shell overhead, 20 sequential invocations |
| startup | hd check empty.hd, settled: peak RSS | 43.7 MB | ≤ 10.0 MB | FAIL | peak resident set including shared pages |
| concurrency | same edits, p95 latency at N = 4 vs N = 1 | 1.68x | ≤ 1.50x | FAIL | same edits, 4 logical CPUs, p95 121 ms vs solo 72 ms, 33/s, CPU/completion 65 ms |
| concurrency | same edits, p95 latency at N = 16 vs N = 1 | 5.71x | ≤ 6.00x | PASS | same edits, 4 logical CPUs, p95 411 ms vs solo 72 ms, 39/s, CPU/completion 81 ms |
| concurrency | distinct edits, p95 latency at N = 4 vs N = 1 | 2.18x | ≤ 1.50x | FAIL | distinct edits, 4 logical CPUs, p95 157 ms vs solo 72 ms, 25/s, CPU/completion 103 ms |
| concurrency | distinct edits, p95 latency at N = 16 vs N = 1 | 7.46x | ≤ 6.00x | FAIL | distinct edits, 4 logical CPUs, p95 537 ms vs solo 72 ms, 30/s, CPU/completion 106 ms |
| disk | artifacts per worktree | 18241 B | ≤ 10.0 MB | PASS | 11 files, shared 85431455 B. Four trees: private 72742 B, shared 86512603 B, shared growth 1081148 B |
| disk | toolchain, once per machine | 56.9 MB | recorded, no target | PASS | toolchain files: /home/runner/work/hd-lang/hd-lang/target/dist/hd |
| parallel-speedup | speedup, 50k lines, 4 threads on 2 cores vs 1 | 2.20x | ≥ 1.20x | PASS | by --jobs |
| cache-contention | dependency cache, 8 concurrent fetches: no corruption | intact | no corruption | PASS |  |
| cache-contention | dependency cache, 8 concurrent fetches: fetched once | 361 B | one fetch | PASS | one check 361 pack bytes, 2 connections. Parallel: 2 connections |
| cache-contention | compilation cache, 8 concurrent checks: no corruption | intact | no corruption | PASS |  |
| cache-contention | compilation cache, 8 concurrent checks: modules checked | 9 | one cold check, zero warm | PASS | one cold check: 9.0 modules. Eight warm checks: 0.0. |
| cache-growth | cache size after 100 edits, cap 5 MB | 31.8 MB | ≤ 5.0 MB | FAIL | cap set by HD_CACHE_MAX_SIZE |
| io-per-check | source files read, warm check after one edit | 1 | ≤ 1 | PASS | 80 stat'ed; 79 source files; edited src/m039.hd |
| fetch-dedup | connections to the remote, 4 worktrees | 2 | = the first worktree's | PASS | first tree 2 connections, 360 pack bytes. Four trees 360 pack bytes. |

## Pillar 3

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| runtime | spectral-norm: Wasmtime / go | 1.02x | ≤ 1.50x | PASS | validated output, median of 3 fresh processes, hd 454 ms, go 444 ms. Sampled 2 of 24 matched workloads. |
| runtime | spectral-norm: Wasmtime / rust | 1.25x | ≤ 1.50x | PASS | validated output, median of 3 fresh processes, hd 454 ms, rust 362 ms. Sampled 2 of 24 matched workloads. |
| runtime | kostya-base64: Wasmtime / go | 0.26x | ≤ 1.50x | PASS | validated output, median of 3 fresh processes, hd 150 ms, go 573 ms. Sampled 2 of 24 matched workloads. |
| runtime | kostya-base64: Wasmtime / rust | 0.47x | ≤ 1.50x | PASS | validated output, median of 3 fresh processes, hd 150 ms, rust 321 ms. Sampled 2 of 24 matched workloads. |
| allocations | guest allocator calls per iteration | unknown | zero in loops, at most one in a chain | N/A | requires checked audit runtime event counters |
| size-startup-heap | tiny program, release Wasm size | 5096 B | ≤ 2048 B | FAIL | benchmarks: fib 4916 B, sum 4746 B, string-build 7915 B, map 8159 B, sort 12351 B |
| size-startup-heap | tiny program, start to first output | 3.0 ms | ≤ 5.0 ms | PASS | release build, run as hd FILE.cwasm |
| size-startup-heap | peak RSS above baseline, map: hd / Node | 0.53x | ≤ 2.00x | PASS | process RSS above empty program: hd 7.5 MB, Node 14.4 MB. Guest heap unavailable. |
| size-startup-heap | peak RSS above baseline, string-build: hd / Node | 0.12x | ≤ 2.00x | PASS | process RSS above empty program: hd 2.5 MB, Node 20.2 MB. Guest heap unavailable. |
| host-call-overhead | Console println, per call | 3.8 µs | ≤ 1.0 µs | FAIL | 100000 calls including I/O, less baseline; release build, run as hd FILE.cwasm |
| host-call-overhead | Fs read_text!, per call | 9.7 µs | ≤ 10 µs | PASS | 10000 calls including I/O, less baseline; release build, run as hd FILE.cwasm |
| host-call-overhead | serde boundary (list_dir!), per call | 20 µs | ≤ 5.0 µs | FAIL | 10000 calls including I/O, less baseline; release build, run as hd FILE.cwasm |
| suspension-overhead | await of a ready value, per await | noise | ≤ 100 ns | N/A | no positive median difference from the empty loop |
| suspension-overhead | all! of two ready tasks, throughput | 13.3M/s | ≥ 1.0M/s | PASS | 150 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | race! of two ready tasks, throughput | 8.3M/s | ≥ 1.0M/s | PASS | 240 ns per iteration; release build, run as hd FILE.cwasm |
| serde-throughput | JSON encode, hd / Node MB/s | 0.38x | ≥ 0.50x | FAIL | 7 paired ratios, p25 0.37x, p75 0.39x; hd 175 MB/s (45488 B document), Node 463 MB/s; HD work 469 ms over 1890 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| serde-throughput | JSON decode, hd / Node MB/s | 0.51x | ≥ 0.50x | PASS | 7 paired ratios, p25 0.51x, p75 0.52x; hd 86 MB/s (45488 B document), Node 168 MB/s; HD work 424 ms over 840 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | string build, hd / Node MB/s | 7.91x | ≥ 0.50x | PASS | 7 paired ratios, p25 7.76x, p75 8.25x; hd 1174 MB/s (1088890 B document), Node 148 MB/s; HD work 407 ms over 460 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | split, hd / Node MB/s | 1.69x | ≥ 0.50x | PASS | 7 paired ratios, p25 1.66x, p75 2.14x; hd 470 MB/s (1088890 B document), Node 284 MB/s; HD work 376 ms over 170 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | regex find_all, hd / Node MB/s | 0.98x | ≥ 0.50x | PASS | 7 paired ratios, p25 0.97x, p75 1.01x; hd 100 MB/s (1088890 B document), Node 102 MB/s; HD work 468 ms over 45 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| dead-code | Wasm bytes per 1,000 lines | 8362 B | ≤ 10240 B | PASS | 16024 B at 1075 lines, 91289 B at 10076 lines; release build, run as hd FILE.wasm |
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
| conformance | listed known failures | 0 | ≤ 0 | PASS | KNOWN_FAILURES.tsv |
| incremental-soundness | incremental equals clean, after each edit | 100.0% | ≥ 100.0% | PASS | 20 of 20 runs matched over 16 edits |

## Recent runs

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
- [2026-12-15T10](daily/2026-12-15T10.json)
- [2026-12-14T11](daily/2026-12-14T11.json)
