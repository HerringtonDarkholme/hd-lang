# Daily goal metrics

Finished: 2026-12-03T15:26:14.805Z. Commit: a741501cc723d71ce7ba400a3e1064b17118d8a6.
Machine: ubuntu-latest, 4 CPUs (AMD EPYC 7763 64-Core Processor).
Compiler: target/dist/hd.

292 passed, 21 failed, 5 n/a.

Timing movements of 10% or less are flagged as noise, not regressions.

## Changed since the previous run

- edit-latency: p50 check after an edit: pass 24 ms → pass 32 ms
- edit-latency: p95 check after an edit: pass 25 ms → pass 38 ms
- cold-check: median cold check, 10k lines: pass 274 ms → pass 369 ms
- test-latency: median edit-then-test: pass 105 ms → pass 145 ms
- pathological: overlapping-from: time at 4x: pass 49 ms → pass 65 ms
- pathological: deep-blocks: time at 4x: pass 22 ms → pass 29 ms
- pathological: deep-parens: time at 4x: pass 22 ms → pass 27 ms
- pathological: method-chain: time at 4x: pass 28 ms → pass 34 ms
- pathological: wide-list-literal: time at 4x: pass 47 ms → pass 60 ms
- pathological: large-enum-match: time at 4x: pass 33 ms → pass 39 ms
- pathological: deep-generic: time at 4x: pass 26 ms → pass 31 ms
- pathological: question-chain: time at 4x: pass 29 ms → pass 39 ms
- pathological: big-file: time at 4x: pass 115 ms → pass 159 ms
- scale: module-path-nest build: pass 7.49x → pass 6.44x
- fmt: hd fmt, 10k lines: pass 27 ms → pass 36 ms
- dev-speed: geomean dev / optimized: pass 1.44x → pass 1.63x
- startup: hd --version: wall time: pass 5.3 ms → pass 6.5 ms
- startup: hd check empty.hd, just written: wall time: pass 6.1 ms → pass 7.6 ms
- startup: hd check empty.hd, settled: wall time: pass 6.1 ms → pass 8.1 ms
- concurrency: p95 latency at N = 4 vs N = 1: pass 1.42x → fail 1.90x
- concurrency: p95 latency at N = 16 vs N = 1: pass 2.75x → pass 3.09x
- proptest-perf: property cases per second: pass 108k/s → fail 76k/s
- proptest-perf: time to shrink a known failure: pass 4.4 ms → pass 7.7 ms
- unit-test-perf: 1,000 unit tests, warm: pass 50 ms → pass 71 ms
- unit-test-perf: overhead per unit test: pass 0.0 ms → pass 0.1 ms
- integration-test-perf: setup per integration test program: pass 6.0 ms → pass 8.3 ms
- integration-test-perf: cost per doc test: pass 4.4 ms → pass 6.0 ms
- runtime: map: hd / Node: pass 0.73x → pass 0.97x
- size-startup-heap: tiny program, start to first output: fail 6.1 ms → fail 7.7 ms
- size-startup-heap: peak heap, map: hd / Node: pass 0.70x → pass 0.87x
- size-startup-heap: peak heap, string-build: hd / Node: pass 0.22x → pass 0.15x
- host-call-overhead: Console println, per call: fail 2.5 µs → fail 2.9 µs
- host-call-overhead: serde boundary (list_dir!), per call: fail 16 µs → fail 18 µs
- suspension-overhead: await of a ready value, per await: pass 3.9 ns → pass 0.00 ns
- suspension-overhead: race! of two ready tasks, throughput: pass 9.2M/s → pass 7.8M/s
- serde-throughput: JSON encode, hd / Node MB/s: fail 0.13x → fail 0.17x
- serde-throughput: JSON decode, hd / Node MB/s: fail 0.18x → fail 0.20x
- text-throughput: string build, hd / Node MB/s: pass 2.40x → pass 2.67x
- text-throughput: split, hd / Node MB/s: pass 0.87x → pass 1.06x

## Pillar 1

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| edit-latency | p50 check after an edit | 32 ms | ≤ 50 ms | PASS |  |
| edit-latency | p95 check after an edit | 38 ms | ≤ 200 ms | PASS |  |
| cold-check | median cold check, 10k lines | 369 ms | ≤ 1000 ms | PASS |  |
| test-latency | median edit-then-test | 145 ms | ≤ 300 ms | PASS |  |
| mistakes | programs with exactly one diagnostic | 100.0% | ≥ 95.0% | PASS | 69 of 69 |
| mistakes | one diagnostic with the expected code | 100.0% | ≥ 95.0% | PASS | 69 of 69 |
| mistakes | fix-it makes hd check pass | 55.1% | ≥ 80.0% | FAIL | 38 of 69 resolved; 38 offered a fix-it |
| mistakes | largest diagnostic text (bytes / 4) | 74 tokens | ≤ 60 tokens | FAIL | largest: interpolate-optional; median 35 tokens, 140 B; 63 of 69 within |
| mistakes | largest diagnostic JSON (bytes / 4) | 197 tokens | ≤ 60 tokens | FAIL | largest: interpolate-optional, 787 B; median 76 tokens, 304 B; 69 diagnostics |
| answer-size | hd doc of a data type | 153 B | ≤ 1000 B | PASS |  |
| answer-size | one failing hd test, text | 319 B | ≤ 800 B | PASS |  |
| answer-size | one failing test, JSON object | 139 B | ≤ 400 B | PASS |  |
| answer-size | one diagnostic, JSON object | 159 B | ≤ 600 B | PASS |  |
| determinism | inputs with byte-identical output | 8 of 8 | all identical | PASS |  |
| pathological | overlapping-from: time at 4x | 65 ms | ≤ 2000 ms | PASS |  |
| pathological | overlapping-from: peak RSS at 4x | 48.1 MB | ≤ 200.0 MB | PASS |  |
| pathological | overlapping-from: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 45 → 65 ms, start-up 35 ms |
| pathological | deep-blocks: time at 4x | 29 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-blocks: peak RSS at 4x | 39.4 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-blocks: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 33 → 29 ms, start-up 35 ms |
| pathological | deep-parens: time at 4x | 27 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-parens: peak RSS at 4x | 41.7 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-parens: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 33 → 27 ms, start-up 35 ms |
| pathological | method-chain: time at 4x | 34 ms | ≤ 2000 ms | PASS |  |
| pathological | method-chain: peak RSS at 4x | 41.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | method-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 31 → 34 ms, start-up 35 ms |
| pathological | iterator-chain: time at 4x | 39 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | iterator-chain: peak RSS at 4x | 42.1 MB | ≤ 200.0 MB | PASS |  |
| pathological | iterator-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 34 → 39 ms, start-up 35 ms |
| pathological | wide-list-literal: time at 4x | 60 ms | ≤ 2000 ms | PASS |  |
| pathological | wide-list-literal: peak RSS at 4x | 47.8 MB | ≤ 200.0 MB | PASS |  |
| pathological | wide-list-literal: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 45 → 60 ms, start-up 35 ms |
| pathological | large-enum-match: time at 4x | 39 ms | ≤ 2000 ms | PASS |  |
| pathological | large-enum-match: peak RSS at 4x | 43.6 MB | ≤ 200.0 MB | PASS |  |
| pathological | large-enum-match: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 41 → 39 ms, start-up 35 ms |
| pathological | deep-generic: time at 4x | 31 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-generic: peak RSS at 4x | 41.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-generic: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 27 → 31 ms, start-up 35 ms |
| pathological | question-chain: time at 4x | 39 ms | ≤ 2000 ms | PASS |  |
| pathological | question-chain: peak RSS at 4x | 44.1 MB | ≤ 200.0 MB | PASS |  |
| pathological | question-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 33 → 39 ms, start-up 35 ms |
| pathological | big-file: time at 4x | 159 ms | ≤ 2000 ms | PASS |  |
| pathological | big-file: peak RSS at 4x | 86.1 MB | ≤ 200.0 MB | PASS |  |
| pathological | big-file: growth exponent | 1.04 | ≤ 1.30 | PASS | 2x→4x; 95 → 159 ms, start-up 35 ms |
| scale | fn-items check | 4.03x | ≤ 5x | PASS | hashes 196314 → 790438 (4.03x, limit 5.00x) |
| scale | fn-items fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | fn-items build | 4.00x | ≤ 5x | PASS | hashes 592880 → 2372687 (4.00x, limit 5.00x) |
| scale | bang-chain check | 4.03x | ≤ 5x | PASS | hashes 190002 → 765250 (4.03x, limit 5.00x) |
| scale | bang-chain fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | bang-chain build | 4.01x | ≤ 5x | PASS | hashes 544395 → 2182167 (4.01x, limit 5.00x) |
| scale | struct-items check | 4.06x | ≤ 5x | PASS | hashes 198110 → 804446 (4.06x, limit 5.00x) |
| scale | struct-items fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | struct-items build | 4.00x | ≤ 5x | PASS | hashes 763630 → 3056618 (4.00x, limit 5.00x) |
| scale | enum-items check | 4.00x | ≤ 5x | PASS | scope_probes 25500 → 102000 (4.00x, limit 5.00x) |
| scale | enum-items fmt | 4.00x | ≤ 5x | PASS | hashes 7576 → 30328 (4.00x, limit 5.00x) |
| scale | enum-items build | 4.00x | ≤ 5x | PASS | hashes 1658540 → 6638826 (4.00x, limit 5.00x) |
| scale | trait-items check | 4.00x | ≤ 5x | PASS | scope_probes 20000 → 80000 (4.00x, limit 5.00x) |
| scale | trait-items fmt | 4.00x | ≤ 5x | PASS | hashes 7576 → 30328 (4.00x, limit 5.00x) |
| scale | trait-items build | 4.00x | ≤ 5x | PASS | hashes 2049042 → 8196591 (4.00x, limit 5.00x) |
| scale | impl-methods check | 4.04x | ≤ 5x | PASS | allocs 215247 → 869847 (4.04x, limit 5.00x) |
| scale | impl-methods fmt | 3.97x | ≤ 5x | PASS | allocs 4045 → 16057 (3.97x, limit 5.00x) |
| scale | impl-methods build | 4.01x | ≤ 5x | PASS | hashes 849185 → 3406024 (4.01x, limit 5.00x) |
| scale | traits-of-one-struct check | 4.00x | ≤ 5x | PASS | allocs 405416 → 1622149 (4.00x, limit 5.00x) |
| scale | traits-of-one-struct fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | traits-of-one-struct build | 4.00x | ≤ 5x | PASS | scope_probes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | impls-of-one-trait check | 4.01x | ≤ 5x | PASS | allocs 379112 → 1521046 (4.01x, limit 5.00x) |
| scale | impls-of-one-trait fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | impls-of-one-trait build | 4.00x | ≤ 5x | PASS | hashes 1772821 → 7098303 (4.00x, limit 5.00x) |
| scale | operator-impls check | 4.01x | ≤ 5x | PASS | allocs 466714 → 1871109 (4.01x, limit 5.00x) |
| scale | operator-impls fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | operator-impls build | 4.00x | ≤ 5x | PASS | hashes 1770341 → 7081578 (4.00x, limit 5.00x) |
| scale | derive-items check | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | derive-items fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | derive-items build | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | dyn-values check | 4.01x | ≤ 5x | PASS | hashes 836932 → 3352496 (4.01x, limit 5.00x) |
| scale | dyn-values fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | dyn-values build | 4.00x | ≤ 5x | PASS | scope_probes 15500 → 62000 (4.00x, limit 5.00x) |
| scale | consts check | 4.00x | ≤ 5x | PASS | hashes 63237 → 253049 (4.00x, limit 5.00x) |
| scale | consts fmt | 3.89x | ≤ 5x | PASS | allocs 2087 → 8109 (3.89x, limit 5.00x) |
| scale | consts build | 4.00x | ≤ 5x | PASS | loan_queries 4506 → 18006 (4.00x, limit 5.00x) |
| scale | local-items check | 4.00x | ≤ 5x | PASS | scope_probes 21500 → 86000 (4.00x, limit 5.00x) |
| scale | local-items fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | local-items build | 4.00x | ≤ 5x | PASS | scope_probes 21500 → 86000 (4.00x, limit 5.00x) |
| scale | syntax-items check | 4.00x | ≤ 5x | PASS | item_body_checks 1700 → 6800 (4.00x, limit 5.00x) |
| scale | syntax-items fmt | 4.00x | ≤ 5x | PASS | hashes 17960 → 71864 (4.00x, limit 5.00x) |
| scale | syntax-items build | 4.00x | ≤ 5x | PASS | item_body_checks 1700 → 6800 (4.00x, limit 5.00x) |
| scale | struct-chain check | 4.04x | ≤ 5x | PASS | hashes 151218 → 611414 (4.04x, limit 5.00x) |
| scale | struct-chain fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | struct-chain-values check | 4.04x | ≤ 5x | PASS | hashes 115912 → 468752 (4.04x, limit 5.00x) |
| scale | struct-chain-values fmt | 4.02x | ≤ 5x | PASS | hashes 2082 → 8370 (4.02x, limit 5.00x) |
| scale | struct-chain-values build | 4.00x | ≤ 5x | PASS | scope_probes 4900 → 19600 (4.00x, limit 5.00x) |
| scale | modules check | 4.00x | ≤ 5x | PASS | hashes 1155589 → 4623445 (4.00x, limit 5.00x) |
| scale | modules fmt | 4.00x | ≤ 5x | PASS | hashes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | modules build | 4.00x | ≤ 5x | PASS | scope_probes 10500 → 42000 (4.00x, limit 5.00x) |
| scale | use-names check | 4.03x | ≤ 5x | PASS | hashes 216437 → 872253 (4.03x, limit 5.00x) |
| scale | use-names fmt | 4.01x | ≤ 5x | PASS | hashes 3783 → 15159 (4.01x, limit 5.00x) |
| scale | use-names build | 4.00x | ≤ 5x | PASS | scope_probes 10500 → 42000 (4.00x, limit 5.00x) |
| scale | generic-fns check | 4.02x | ≤ 5x | PASS | hashes 304281 → 1223013 (4.02x, limit 5.00x) |
| scale | generic-fns fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | generic-fns build | 4.01x | ≤ 5x | PASS | hashes 1082579 → 4339192 (4.01x, limit 5.00x) |
| scale | generic-params check | 4.11x | ≤ 5x | PASS | hashes 15950 → 65502 (4.11x, limit 5.00x) |
| scale | generic-params fmt | 4.10x | ≤ 10x | PASS | alloc_bytes 358694 → 1471388 (4.10x, limit 10.00x) |
| scale | generic-params build | 4.00x | ≤ 5x | PASS | scope_probes 800 → 3200 (4.00x, limit 5.00x) |
| scale | param-bounds check | 4.01x | ≤ 5x | PASS | hashes 56218 → 225318 (4.01x, limit 5.00x) |
| scale | param-bounds fmt | 4.04x | ≤ 5x | PASS | hashes 616 → 2488 (4.04x, limit 5.00x) |
| scale | param-bounds build | 4.00x | ≤ 5x | PASS | scope_probes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | type-defaults check | 4.00x | ≤ 5x | PASS | scope_probes 31000 → 124000 (4.00x, limit 5.00x) |
| scale | type-defaults fmt | 4.00x | ≤ 5x | PASS | hashes 7576 → 30328 (4.00x, limit 5.00x) |
| scale | type-defaults build | 4.00x | ≤ 5x | PASS | scope_probes 31000 → 124000 (4.00x, limit 5.00x) |
| scale | alias-chain check | 4.00x | ≤ 5x | PASS | scope_probes 6600 → 26400 (4.00x, limit 5.00x) |
| scale | alias-chain fmt | 4.03x | ≤ 5x | PASS | hashes 1234 → 4978 (4.03x, limit 5.00x) |
| scale | alias-chain build | 4.00x | ≤ 5x | PASS | scope_probes 6600 → 26400 (4.00x, limit 5.00x) |
| scale | row-chain check | 4.02x | ≤ 5x | PASS | hashes 222980 → 897036 (4.02x, limit 5.00x) |
| scale | row-chain fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | row-chain build | 4.01x | ≤ 5x | PASS | hashes 661773 → 2652333 (4.01x, limit 5.00x) |
| scale | row-traits check | 4.00x | ≤ 5x | PASS | scope_probes 2300 → 9200 (4.00x, limit 5.00x) |
| scale | row-traits fmt | 4.04x | ≤ 5x | PASS | hashes 616 → 2488 (4.04x, limit 5.00x) |
| scale | row-traits build | 4.00x | ≤ 5x | PASS | scope_probes 2300 → 9200 (4.00x, limit 5.00x) |
| scale | closures check | 4.01x | ≤ 5x | PASS | hashes 164519 → 659439 (4.01x, limit 5.00x) |
| scale | closures fmt | 3.94x | ≤ 5x | PASS | allocs 3061 → 12073 (3.94x, limit 5.00x) |
| scale | closures build | 4.00x | ≤ 5x | PASS | hashes 935285 → 3742376 (4.00x, limit 5.00x) |
| scale | generic-local-fns check | 4.03x | ≤ 5x | PASS | hashes 244211 → 984015 (4.03x, limit 5.00x) |
| scale | generic-local-fns fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | generic-local-fns build | 4.00x | ≤ 5x | PASS | hashes 1212106 → 4851278 (4.00x, limit 5.00x) |
| scale | let-statements check | 4.00x | ≤ 5x | PASS | scope_probes 500 → 2000 (4.00x, limit 5.00x) |
| scale | let-statements fmt | 3.94x | ≤ 5x | PASS | allocs 2554 → 10066 (3.94x, limit 5.00x) |
| scale | let-statements build | 4.09x | ≤ 5x | PASS | hashes 289228 → 1181545 (4.09x, limit 5.00x) |
| scale | matches check | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | matches fmt | 3.97x | ≤ 5x | PASS | allocs 6057 → 24069 (3.97x, limit 5.00x) |
| scale | matches build | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | enum-arms check | 4.00x | ≤ 5x | PASS | scope_probes 5000 → 20000 (4.00x, limit 5.00x) |
| scale | enum-arms fmt | 3.91x | ≤ 5x | PASS | allocs 1551 → 6065 (3.91x, limit 5.00x) |
| scale | enum-arms build | 4.00x | ≤ 5x | PASS | hashes 240505 → 962257 (4.00x, limit 5.00x) |
| scale | tuple-patterns check | 4.04x | ≤ 5x | PASS | hashes 90769 → 366841 (4.04x, limit 5.00x) |
| scale | tuple-patterns fmt | 3.95x | ≤ 5x | PASS | allocs 3054 → 12066 (3.95x, limit 5.00x) |
| scale | tuple-patterns build | 4.01x | ≤ 5x | PASS | hashes 467035 → 1873662 (4.01x, limit 5.00x) |
| scale | range-patterns check | 4.02x | ≤ 5x | PASS | hashes 255611 → 1028795 (4.02x, limit 5.00x) |
| scale | range-patterns fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | range-patterns build | 4.00x | ≤ 5x | PASS | hashes 1010453 → 4043224 (4.00x, limit 5.00x) |
| scale | wide-struct check | 4.00x | ≤ 5x | PASS | scope_probes 4500 → 18000 (4.00x, limit 5.00x) |
| scale | wide-struct fmt | 3.95x | ≤ 5x | PASS | allocs 2544 → 10056 (3.95x, limit 5.00x) |
| scale | wide-struct build | 4.00x | ≤ 5x | PASS | scope_probes 4500 → 18000 (4.00x, limit 5.00x) |
| scale | call-args check | 4.03x | ≤ 5x | PASS | hashes 4480 → 18068 (4.03x, limit 5.00x) |
| scale | call-args fmt | 4.10x | ≤ 10x | PASS | alloc_bytes 369669 → 1515333 (4.10x, limit 10.00x) |
| scale | call-args build | 4.03x | ≤ 5x | PASS | hashes 24336 → 98020 (4.03x, limit 5.00x) |
| scale | binary-chain check | 4.00x | ≤ 5x | PASS | hashes 2500 → 10000 (4.00x, limit 5.00x) |
| scale | binary-chain fmt | 3.78x | ≤ 5x | PASS | allocs 545 → 2060 (3.78x, limit 5.00x) |
| scale | binary-chain build | 4.04x | ≤ 5x | PASS | hashes 36420 → 147021 (4.04x, limit 5.00x) |
| scale | interpolation check | 4.00x | ≤ 5x | PASS | trait_lookup 2501 → 10001 (4.00x, limit 5.00x) |
| scale | interpolation fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | interpolation build | 4.03x | ≤ 5x | PASS | hashes 4582960 → 18484357 (4.03x, limit 5.00x) |
| scale | list-literal check | 4.00x | ≤ 5x | PASS | hashes 7392 → 29580 (4.00x, limit 5.00x) |
| scale | list-literal fmt | 3.82x | ≤ 5x | PASS | allocs 533 → 2038 (3.82x, limit 5.00x) |
| scale | list-literal build | 4.11x | ≤ 5x | PASS | hashes 60401 → 248397 (4.11x, limit 5.00x) |
| scale | method-chain check | 4.00x | ≤ 5x | PASS | trait_lookup 500 → 2000 (4.00x, limit 5.00x) |
| scale | method-chain fmt | 4.04x | ≤ 10x | PASS | alloc_bytes 856129 → 3458711 (4.04x, limit 10.00x) |
| scale | method-chain build | 4.00x | ≤ 5x | PASS | trait_lookup 500 → 2000 (4.00x, limit 5.00x) |
| scale | pipe-chain check | 4.00x | ≤ 5x | PASS | scope_probes 500 → 2000 (4.00x, limit 5.00x) |
| scale | pipe-chain fmt | 3.77x | ≤ 5x | PASS | allocs 546 → 2056 (3.77x, limit 5.00x) |
| scale | pipe-chain build | 4.00x | ≤ 5x | PASS | scope_probes 500 → 2000 (4.00x, limit 5.00x) |
| scale | question-chain check | 4.00x | ≤ 5x | PASS | scope_probes 500 → 2000 (4.00x, limit 5.00x) |
| scale | question-chain fmt | 3.94x | ≤ 5x | PASS | allocs 1533 → 6044 (3.94x, limit 5.00x) |
| scale | question-chain build | 4.00x | ≤ 5x | PASS | scope_probes 500 → 2000 (4.00x, limit 5.00x) |
| scale | if-nest check | 3.91x | ≤ 15.11x | PASS | hashes 774 → 3030 (3.91x, limit 15.11x) |
| scale | if-nest fmt | - | ≤ 15.11x | PASS | no counter reached the floor |
| scale | if-nest build | 4.08x | ≤ 15.11x | PASS | hashes 6588 → 26887 (4.08x, limit 15.11x) |
| scale | block-nest check | 3.94x | ≤ 15.29x | PASS | hashes 832 → 3280 (3.94x, limit 15.29x) |
| scale | block-nest fmt | - | ≤ 15.29x | PASS | no counter reached the floor |
| scale | block-nest build | 4.04x | ≤ 15.29x | PASS | hashes 7118 → 28788 (4.04x, limit 15.29x) |
| scale | for-nest check | 5.51x | ≤ 14.5x | PASS | hashes 3730 → 20554 (5.51x, limit 14.50x) |
| scale | for-nest fmt | - | ≤ 14.5x | PASS | no counter reached the floor |
| scale | for-nest build | 4.11x | ≤ 14.5x | PASS | hashes 32399 → 133016 (4.11x, limit 14.50x) |
| scale | while-nest check | 3.87x | ≤ 15.11x | PASS | hashes 1053 → 4077 (3.87x, limit 15.11x) |
| scale | while-nest fmt | - | ≤ 15.11x | PASS | no counter reached the floor |
| scale | while-nest build | 4.00x | ≤ 15.11x | PASS | control 400 → 1600 (4.00x, limit 15.11x) |
| scale | match-nest check | 4.74x | ≤ 16.03x | PASS | hashes 1928 → 9148 (4.74x, limit 16.03x) |
| scale | match-nest fmt | - | ≤ 16.03x | PASS | no counter reached the floor |
| scale | match-nest build | 4.24x | ≤ 16.03x | PASS | hashes 8062 → 34171 (4.24x, limit 16.03x) |
| scale | closure-nest check | 4.17x | ≤ 11.45x | PASS | hashes 2664 → 11102 (4.17x, limit 11.45x) |
| scale | closure-nest fmt | - | ≤ 11.45x | PASS | no counter reached the floor |
| scale | closure-nest build | 7.44x | ≤ 11.45x | PASS | hashes 16112 → 119865 (7.44x, limit 11.45x) |
| scale | option-nest check | 4.18x | ≤ 5x | PASS | hashes 1864 → 7792 (4.18x, limit 5.00x) |
| scale | option-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | option-nest build | 4.09x | ≤ 5x | PASS | hashes 13458 → 55099 (4.09x, limit 5.00x) |
| scale | list-type-nest check | 4.26x | ≤ 5x | PASS | hashes 1304 → 5549 (4.26x, limit 5.00x) |
| scale | list-type-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | list-type-nest build | 4.01x | ≤ 5x | PASS | hashes 6175 → 24755 (4.01x, limit 5.00x) |
| scale | generic-nest check | 4.32x | ≤ 5x | PASS | hashes 1640 → 7079 (4.32x, limit 5.00x) |
| scale | generic-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-nest build | 4.88x | ≤ 5x | PASS | hashes 7554 → 36841 (4.88x, limit 5.00x) |
| scale | paren-nest check | 3.70x | ≤ 5x | PASS | allocs 364 → 1348 (3.70x, limit 5.00x) |
| scale | paren-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | paren-nest build | 3.81x | ≤ 5x | PASS | allocs 915 → 3490 (3.81x, limit 5.00x) |
| scale | arith-nest check | 4.00x | ≤ 5x | PASS | hashes 440 → 1760 (4.00x, limit 5.00x) |
| scale | arith-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | arith-nest build | 4.17x | ≤ 5x | PASS | hashes 7570 → 31563 (4.17x, limit 5.00x) |
| scale | bool-nest check | 3.95x | ≤ 5x | PASS | hashes 391 → 1543 (3.95x, limit 5.00x) |
| scale | bool-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | bool-nest build | 4.09x | ≤ 5x | PASS | use_facts 855 → 3495 (4.09x, limit 5.00x) |
| scale | bit-nest check | 3.99x | ≤ 5x | PASS | hashes 820 → 3268 (3.99x, limit 5.00x) |
| scale | bit-nest fmt | 5.82x | ≤ 10x | PASS | alloc_bytes 209577 → 1219426 (5.82x, limit 10.00x) |
| scale | bit-nest build | 4.24x | ≤ 5x | PASS | hashes 11197 → 47461 (4.24x, limit 5.00x) |
| scale | tuple-nest check | 4.10x | ≤ 5x | PASS | hashes 2002 → 8202 (4.10x, limit 5.00x) |
| scale | tuple-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | tuple-nest build | 4.02x | ≤ 5x | PASS | hashes 13263 → 53323 (4.02x, limit 5.00x) |
| scale | tuple-nest-string check | 4.06x | ≤ 5x | PASS | hashes 2023 → 8223 (4.06x, limit 5.00x) |
| scale | tuple-nest-string fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | tuple-nest-string build | 4.31x | ≤ 5x | PASS | control 406 → 1750 (4.31x, limit 5.00x) |
| scale | if-expr-nest check | 3.74x | ≤ 5x | PASS | hashes 324 → 1212 (3.74x, limit 5.00x) |
| scale | if-expr-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | if-expr-nest build | 3.83x | ≤ 5x | PASS | use_facts 628 → 2404 (3.83x, limit 5.00x) |
| scale | call-nest check | 3.86x | ≤ 5x | PASS | hashes 571 → 2203 (3.86x, limit 5.00x) |
| scale | call-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | call-nest build | 2.87x | ≤ 5x | PASS | hashes 5386 → 15433 (2.87x, limit 5.00x) |
| scale | index-nest check | - | ≤ 5x | PASS | no counter reached the floor |
| scale | index-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | index-nest build | 4.07x | ≤ 5x | PASS | hashes 3292 → 13382 (4.07x, limit 5.00x) |
| scale | fn-nest check | 4.02x | ≤ 13.42x | PASS | hashes 2900 → 11648 (4.02x, limit 13.42x) |
| scale | fn-nest fmt | - | ≤ 13.42x | PASS | no counter reached the floor |
| scale | fn-nest build | 4.01x | ≤ 13.42x | PASS | hashes 13102 → 52538 (4.01x, limit 13.42x) |
| scale | module-path-nest check | 5.07x | ≤ 14.36x | PASS | hashes 35284 → 178996 (5.07x, limit 14.36x) |
| scale | module-path-nest fmt | 10.02x | ≤ 28.72x | PASS | alloc_bytes 162121 → 1623810 (10.02x, limit 28.72x) |
| scale | module-path-nest build | 6.44x | ≤ 14.36x | PASS | hashes 2155 → 13875 (6.44x, limit 14.36x) |
| scale | coverage: node kinds | 122/122 | 122/122 | PASS | exempt: Error |
| scale | coverage: node kinds repeated | 113/122 | reported | PASS | in no repeat shape: ReturnStmt, RangeExpr, LogicalOrExpr, LogicalAndExpr, BitwiseOrExpr, BitwiseXorExpr, BitwiseAndExpr, ShiftExpr, WhileExpr; exempt: Error |
| scale | coverage: node kinds nested | 59/122 | reported | PASS | in no nest shape: EnumDecl, TraitDecl, ImplDecl, TypeDecl, TestsBlock, Decorator, DefaultValue, ConstParameter, LifetimeParameter, BoundList, WhereClause, WhereBound, TypeDefault, ConstArgument, AssociatedTypeBinding, NamedArgument, EmbeddedField, EnumVariant, VariantSharedData, AssociatedTypeDecl, Derivation, DiscardStmt, BreakStmt, ContinueStmt, UsingStmt, ElseIfClause, MatchGuard, PipeExpr, RefExpr, DerefExpr, PowerExpr, TryExpr, SuspendExpr, PathExpr, TypeArgsExpr, TrailingCallExpr, PlaceholderExpr, MapExpr, MapEntry, SpreadExpr, ComprehensionExpr, ComprehensionFor, ComprehensionIf, ContextExpr, ContextEntry, Interpolation, LiteralPattern, NamedPattern, DataPattern, DataPatternField, SpreadPattern, RangePattern, DynType, ImplType, RefType, UnionType, ParenType, FunctionType, ProjectionType, ContextType, RestType, InferType, MarkerBound; exempt: Error |
| recheck-precision | modules rechecked, private body edit | 1 | ≤ 1 | PASS |  |
| recheck-precision | modules rechecked, public signature edit | 4 | ≤ 3 | FAIL | m004 and its dependents |
| errors-per-run | semantic: 10 mistakes reported once | 10 of 10 | all, once | PASS | 0 reported twice or more; 0 on other lines |
| errors-per-run | mixed: 10 mistakes reported once | 10 of 10 | all, once | PASS | 0 reported twice or more; 0 on other lines |
| diag-location | diagnostics on the mistake's line | 98.6% | ≥ 95.0% | PASS | 68 of 69; misses: operator-line-break@9 |
| fixit-safety | fix-its that add no error | 100.0% | ≥ 100.0% | PASS | 38 of 38 safe |
| fmt | hd fmt, 10k lines | 36 ms | ≤ 200 ms | PASS |  |
| fmt | second hd fmt changes nothing | no change | idempotent | PASS |  |
| check-cost | checked run time / unchecked run time | 2.02x | ≤ 1.30x | FAIL | checked 378 ms, unchecked 187 ms |
| dev-speed | geomean dev / optimized | 1.63x | ≤ 4.00x | PASS | fib 0.99x, sum 1.96x, string-build 1.79x, map 1.24x, sort 2.68x |
| dev-speed | worst case dev / optimized | 2.68x | ≤ 10.00x | PASS | sort |

## Pillar 2

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| resources | warm check, 10k lines: CPU time | 0.0 ms | ≤ 200 ms | PASS |  |
| resources | warm check, 10k lines: peak RSS | 17.4 MB | ≤ 50.0 MB | PASS |  |
| resources | check, small, cold | 0.15 CPU-s, 58.4 MB | completes ≤ 30 s | PASS | wall 157 ms |
| resources | check, small, warm | 0.00 CPU-s, 17.2 MB | completes ≤ 30 s | PASS | wall 7.9 ms |
| resources | test, small, cold | 0.97 CPU-s, 132.1 MB | completes ≤ 30 s | PASS | wall 991 ms |
| resources | test, small, warm | 0.01 CPU-s, 37.9 MB | completes ≤ 30 s | PASS | wall 33 ms |
| resources | build, small, cold | 0.78 CPU-s, 118.6 MB | completes ≤ 30 s | PASS | wall 795 ms |
| resources | build, small, warm | 0.00 CPU-s, 17.4 MB | completes ≤ 30 s | PASS | wall 8.3 ms |
| resources | check, 10k, cold | 0.36 CPU-s, 94.0 MB | completes ≤ 30 s | PASS | wall 374 ms |
| resources | check, 10k, warm | 0.00 CPU-s, 17.4 MB | completes ≤ 30 s | PASS | wall 9.4 ms |
| resources | test, 10k, cold | 1.52 CPU-s, 181.6 MB | completes ≤ 30 s | PASS | wall 1530 ms |
| resources | test, 10k, warm | 0.06 CPU-s, 57.8 MB | completes ≤ 30 s | PASS | wall 73 ms |
| resources | build, 10k, cold | 0.78 CPU-s, 120.4 MB | completes ≤ 30 s | PASS | wall 795 ms |
| resources | build, 10k, warm | 0.00 CPU-s, 17.5 MB | completes ≤ 30 s | PASS | wall 11 ms |
| resources | check, 50k, cold | 1.33 CPU-s, 242.2 MB | completes ≤ 150 s | PASS | wall 1343 ms |
| resources | check, 50k, warm | 0.00 CPU-s, 21.4 MB | completes ≤ 150 s | PASS | wall 17 ms |
| resources | test, 50k, cold | 3.91 CPU-s, 404.6 MB | completes ≤ 150 s | PASS | wall 3917 ms |
| resources | test, 50k, warm | 0.25 CPU-s, 116.9 MB | completes ≤ 150 s | PASS | wall 262 ms |
| resources | build, 50k, cold | 0.84 CPU-s, 130.7 MB | completes ≤ 150 s | PASS | wall 849 ms |
| resources | build, 50k, warm | 0.00 CPU-s, 21.3 MB | completes ≤ 150 s | PASS | wall 17 ms |
| long-session | RSS growth, REPL inputs 100 to 1000 | 712.6 MB | ≤ 22.0 MB | FAIL | RSS 101.4 MB at input 100, 814.0 MB at input 1000; build per input 141 ms at 50, 1395 ms at 1000; 4 KiB pages |
| startup | hd --version: wall time | 6.5 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: peak RSS | 9.8 MB | ≤ 10.0 MB | PASS |  |
| startup | hd check empty.hd, just written: wall time | 7.6 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: peak RSS | 16.9 MB | ≤ 10.0 MB | FAIL |  |
| startup | hd check empty.hd, settled: wall time | 8.1 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: peak RSS | 16.5 MB | ≤ 10.0 MB | FAIL |  |
| concurrency | p95 latency at N = 4 vs N = 1 | 1.90x | ≤ 1.50x | FAIL | p95 135 ms at N = 1; 4 cores; total CPU 430 ms |
| concurrency | p95 latency at N = 16 vs N = 1 | 3.09x | ≤ 6.00x | PASS | p95 135 ms at N = 1; 4 cores; total CPU 860 ms |
| concurrency | total CPU growth exponent, N = 1 to 16 | 0.54 | &lt; 1.00 (sublinear) | PASS | 190 ms at N = 1, 860 ms at N = 16 |
| disk | artifacts per worktree | 0.0 MB | ≤ 10.0 MB | PASS | 10 files; HD_CACHE 15.1 MB, shared per user, not counted |
| disk | toolchain, once per machine | 35.3 MB | recorded, no target | PASS | toolchain files: /home/runner/work/hd-lang/hd-lang/target/dist/hd |
| parallel-speedup | speedup, 50k lines, 4 threads vs 1 | 2.05x | ≥ 2.40x | FAIL | by --jobs |
| cache-contention | dependency cache, 8 concurrent fetches: no corruption | intact | no corruption | PASS |  |
| cache-contention | dependency cache, 8 concurrent fetches: fetched once | 16 | ≤ 2, one check's connections | FAIL | connections to the remote |
| cache-contention | compilation cache, 8 concurrent checks: no corruption | intact | no corruption | PASS |  |
| cache-contention | compilation cache, 8 concurrent checks: written once | 316 files | the files of one check's cache | FAIL | one check alone: 36 files |
| cache-growth | cache size after 100 edits, cap 5 MB | 13.5 MB | ≤ 5.0 MB | FAIL | cap set by HD_CACHE_MAX_SIZE |
| io-per-check | source files read, warm check after one edit | 1 | ≤ 1 | PASS | 80 stat'ed; 79 source files; edited src/m039.hd |
| fetch-dedup | connections to the remote, 4 worktrees | 2 | = the first worktree's | PASS | the first worktree's: 2 |

## Pillar 3

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| proptest-perf | property cases per second | 76k/s | ≥ 100k/s | FAIL | 6000 extra cases took 79 ms; hd test, median of 3 |
| proptest-perf | time to shrink a known failure | 7.7 ms | ≤ 1000 ms | PASS | shrink=500 minus shrink=0, median of 3 |
| unit-test-perf | 1,000 unit tests, warm | 71 ms | ≤ 1000 ms | PASS | the run reports 1000 of 1000 passed |
| unit-test-perf | overhead per unit test | 0.1 ms | ≤ 1.0 ms | PASS | 100 tests: 24 ms |
| integration-test-perf | setup per integration test program | 8.3 ms | ≤ 20 ms | PASS | 10 programs: 102 ms for 21 tests, 4.8 ms per test |
| integration-test-perf | total time growth in programs | 0.832 | exponent &lt; 1 (sublinear) | PASS | beyond the 0-program run: 22 ms at 2, 86 ms at 10 programs |
| integration-test-perf | cost per doc test | 6.0 ms | ≤ 20 ms | PASS | 10 doc tests: 76 ms; the run reports 11 of 11 passed |
| runtime | geomean hd / Node | 0.46x | ≤ 1.50x | PASS | 5 cases |
| runtime | fib: hd / Node | 0.72x | ≤ 3.00x | PASS | hd 7.1 ms (p10 7.0, p90 7.4), Node 9.9 ms, Python 97 ms; release build, run as hd run |
| runtime | sum: hd / Node | 0.12x | ≤ 3.00x | PASS | hd 6.3 ms (p10 6.3, p90 6.4), Node 53 ms, Python 283 ms; release build, run as hd run |
| runtime | string-build: hd / Node | 0.55x | ≤ 3.00x | PASS | hd 3.4 ms (p10 3.4, p90 3.5), Node 6.3 ms, Python 15 ms; release build, run as hd run |
| runtime | map: hd / Node | 0.97x | ≤ 3.00x | PASS | hd 7.1 ms (p10 7.1, p90 7.1), Node 7.4 ms, Python 18 ms; release build, run as hd run |
| runtime | sort: hd / Node | 0.45x | ≤ 3.00x | PASS | hd 11 ms (p10 11, p90 11), Node 24 ms, Python 19 ms; release build, run as hd run |
| allocations | counted loop, bytes per iteration | - | 0 allocations (&lt; 1 B/iter) | N/A | not supported by this hd: the program does not run on Node, so V8 heap statistics are out of reach, and no other allocation counter is known |
| allocations | list loop, bytes per iteration | - | 0 allocations (&lt; 1 B/iter) | N/A | not supported by this hd: the program does not run on Node, so V8 heap statistics are out of reach, and no other allocation counter is known |
| allocations | map loop, bytes per iteration | - | 0 allocations (&lt; 1 B/iter) | N/A | not supported by this hd: the program does not run on Node, so V8 heap statistics are out of reach, and no other allocation counter is known |
| allocations | iterator chain, bytes per iteration | - | ≤ 1 allocation (≤ 32 B/iter) | N/A | not supported by this hd: the program does not run on Node, so V8 heap statistics are out of reach, and no other allocation counter is known |
| size-startup-heap | tiny program, release Wasm size | - | ≤ 2048 B | N/A | not supported by this hd: the build wrote no .wasm file (release build, run as hd run) |
| size-startup-heap | tiny program, start to first output | 7.7 ms | ≤ 5.0 ms | FAIL | release build, run as hd run |
| size-startup-heap | peak heap, map: hd / Node | 0.87x | ≤ 2.00x | PASS | hd +12.2 MB, Node +14.0 MB over an empty program |
| size-startup-heap | peak heap, string-build: hd / Node | 0.15x | ≤ 2.00x | PASS | hd +2.9 MB, Node +19.8 MB over an empty program |
| host-call-overhead | Console println, per call | 2.9 µs | ≤ 1.0 µs | FAIL | 100000 calls; release build, run as hd run |
| host-call-overhead | Fs read_text!, per call | 9.4 µs | ≤ 10 µs | PASS | 10000 calls; release build, run as hd run Timing change ≤10%: noise. |
| host-call-overhead | serde boundary (list_dir!), per call | 18 µs | ≤ 5.0 µs | FAIL | 10000 calls; release build, run as hd run |
| suspension-overhead | await of a ready value, per await | 0.00 ns | ≤ 100 ns | PASS | -0.38 ns per iteration; release build, run as hd run |
| suspension-overhead | all! of two ready tasks, throughput | 11.3M/s | ≥ 1.0M/s | PASS | 178 ns per iteration; release build, run as hd run |
| suspension-overhead | race! of two ready tasks, throughput | 7.8M/s | ≥ 1.0M/s | PASS | 257 ns per iteration; release build, run as hd run |
| serde-throughput | JSON encode, hd / Node MB/s | 0.17x | ≥ 0.50x | FAIL | hd 78 MB/s (45488 B document), Node 471 MB/s; release build, run as hd run |
| serde-throughput | JSON decode, hd / Node MB/s | 0.20x | ≥ 0.50x | FAIL | hd 33 MB/s (45488 B document), Node 164 MB/s; release build, run as hd run |
| text-throughput | string build, hd / Node MB/s | 2.67x | ≥ 0.50x | PASS | hd 321 MB/s, Node 120 MB/s; 100000 words, 1088890 bytes per text; hd StringBuilder, Node Array.join; release build, run as hd run |
| text-throughput | split, hd / Node MB/s | 1.06x | ≥ 0.50x | PASS | hd 397 MB/s, Node 374 MB/s; 100000 words, 1088890 bytes per text; release build, run as hd run |
| text-throughput | regex find_all, hd / Node MB/s | 0.54x | ≥ 0.50x | PASS | hd 51 MB/s, Node 96 MB/s; 100000 words, 1088890 bytes per text; release build, run as hd run |
| dead-code | Wasm bytes per 1,000 lines | - | ≤ 10240 B | FAIL | the build wrote no file to measure (release build, run as hd run) |
| dead-code | no unused std in the program | - | none | FAIL | the build wrote no file to measure (release build, run as hd run) |
| long-run-memory | RSS growth after warm-up, 1 min | 0.0 MB | ≤ 10.0 MB | PASS | 13606000 requests; RSS 36.5 MB after warm-up, 36.5 MB at the end; release build, run as hd run |

## Correctness gate

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| conformance | pass rate, known failures excluded | 100.0% | ≥ 100.0% | PASS | 9882 of 9882 unlisted cases passed |
| conformance | listed known failures | 0 | ≤ 0 | PASS | KNOWN_FAILURES.tsv |
| incremental-soundness | incremental equals clean, after each edit | 100.0% | ≥ 100.0% | PASS | 20 of 20 runs matched over 16 edits |

## Recent runs

- [2026-12-03T15](daily/2026-12-03T15.json)
- [2026-12-03T05](daily/2026-12-03T05.json)
- [2026-12-02T19](daily/2026-12-02T19.json)
- [2026-12-02T10](daily/2026-12-02T10.json)
- [2026-12-01T13](daily/2026-12-01T13.json)
- [2026-12-01T02](daily/2026-12-01T02.json)
- [2026-11-30T05](daily/2026-11-30T05.json)
- [2026-11-29T20](daily/2026-11-29T20.json)
- [2026-11-29T04](daily/2026-11-29T04.json)
- [2026-11-28T20](daily/2026-11-28T20.json)
- [2026-11-28T05](daily/2026-11-28T05.json)
- [2026-11-27T21](daily/2026-11-27T21.json)
- [2026-11-27T06](daily/2026-11-27T06.json)
- [2026-11-26T21](daily/2026-11-26T21.json)
- [2026-11-26T06](daily/2026-11-26T06.json)
- [2026-11-25T21](daily/2026-11-25T21.json)
- [2026-11-25T06](daily/2026-11-25T06.json)
- [2026-11-24T22](daily/2026-11-24T22.json)
- [2026-11-24T07](daily/2026-11-24T07.json)
- [2026-11-24T00](daily/2026-11-24T00.json)
- [2026-11-23T04](daily/2026-11-23T04.json)
- [2026-11-22T19](daily/2026-11-22T19.json)
- [2026-11-22T04](daily/2026-11-22T04.json)
- [2026-11-21T19](daily/2026-11-21T19.json)
- [2026-11-21T05](daily/2026-11-21T05.json)
- [2026-11-20T20](daily/2026-11-20T20.json)
- [2026-11-20T05](daily/2026-11-20T05.json)
- [2026-11-19T20](daily/2026-11-19T20.json)
