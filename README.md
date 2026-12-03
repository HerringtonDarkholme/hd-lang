# Daily goal metrics

Finished: 2026-12-03T23:02:03.894Z. Commit: e7547a23ec218355101614646aba8e940276111c.
Machine: ubuntu-latest, 4 CPUs (AMD EPYC 9V74 80-Core Processor).
Compiler: target/dist/hd.

292 passed, 21 failed, 5 n/a.

Timing movements of 10% or less are flagged as noise, not regressions.

## Changed since the previous run

- edit-latency: p50 check after an edit: pass 32 ms → pass 25 ms
- edit-latency: p95 check after an edit: pass 38 ms → pass 30 ms
- cold-check: median cold check, 10k lines: pass 369 ms → pass 288 ms
- test-latency: median edit-then-test: pass 145 ms → pass 108 ms
- pathological: overlapping-from: time at 4x: pass 65 ms → pass 50 ms
- pathological: deep-blocks: time at 4x: pass 29 ms → pass 24 ms
- pathological: deep-parens: time at 4x: pass 27 ms → pass 24 ms
- pathological: method-chain: time at 4x: pass 34 ms → pass 29 ms
- pathological: iterator-chain: time at 4x: pass 39 ms → pass 30 ms
- pathological: wide-list-literal: time at 4x: pass 60 ms → pass 46 ms
- pathological: large-enum-match: time at 4x: pass 39 ms → pass 33 ms
- pathological: deep-generic: time at 4x: pass 31 ms → pass 25 ms
- pathological: question-chain: time at 4x: pass 39 ms → pass 30 ms
- pathological: big-file: time at 4x: pass 159 ms → pass 117 ms
- fmt: hd fmt, 10k lines: pass 36 ms → pass 27 ms
- startup: hd check empty.hd, just written: wall time: pass 7.6 ms → pass 6.4 ms
- startup: hd check empty.hd, settled: wall time: pass 8.1 ms → pass 6.4 ms
- concurrency: p95 latency at N = 4 vs N = 1: fail 1.90x → fail 2.58x
- proptest-perf: property cases per second: fail 76k/s → fail 95k/s
- proptest-perf: time to shrink a known failure: pass 7.7 ms → pass 3.7 ms
- unit-test-perf: 1,000 unit tests, warm: pass 71 ms → pass 53 ms
- unit-test-perf: overhead per unit test: pass 0.1 ms → pass 0.0 ms
- integration-test-perf: setup per integration test program: pass 8.3 ms → pass 6.0 ms
- integration-test-perf: cost per doc test: pass 6.0 ms → pass 3.9 ms
- runtime: map: hd / Node: pass 0.97x → pass 0.71x
- size-startup-heap: peak heap, map: hd / Node: pass 0.87x → pass 0.56x
- size-startup-heap: peak heap, string-build: hd / Node: pass 0.15x → pass 0.17x
- host-call-overhead: Console println, per call: fail 2.9 µs → fail 2.4 µs
- host-call-overhead: serde boundary (list_dir!), per call: fail 18 µs → fail 16 µs
- suspension-overhead: race! of two ready tasks, throughput: pass 7.8M/s → pass 9.3M/s
- serde-throughput: JSON encode, hd / Node MB/s: fail 0.17x → fail 0.13x
- serde-throughput: JSON decode, hd / Node MB/s: fail 0.20x → fail 0.17x
- text-throughput: split, hd / Node MB/s: pass 1.06x → pass 0.85x

## Pillar 1

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| edit-latency | p50 check after an edit | 25 ms | ≤ 50 ms | PASS |  |
| edit-latency | p95 check after an edit | 30 ms | ≤ 200 ms | PASS |  |
| cold-check | median cold check, 10k lines | 288 ms | ≤ 1000 ms | PASS |  |
| test-latency | median edit-then-test | 108 ms | ≤ 300 ms | PASS |  |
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
| pathological | overlapping-from: time at 4x | 50 ms | ≤ 2000 ms | PASS |  |
| pathological | overlapping-from: peak RSS at 4x | 48.4 MB | ≤ 200.0 MB | PASS |  |
| pathological | overlapping-from: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 39 → 50 ms, start-up 24 ms |
| pathological | deep-blocks: time at 4x | 24 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-blocks: peak RSS at 4x | 42.1 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-blocks: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 24 → 24 ms, start-up 24 ms |
| pathological | deep-parens: time at 4x | 24 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-parens: peak RSS at 4x | 42.1 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-parens: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 23 → 24 ms, start-up 24 ms |
| pathological | method-chain: time at 4x | 29 ms | ≤ 2000 ms | PASS |  |
| pathological | method-chain: peak RSS at 4x | 42.4 MB | ≤ 200.0 MB | PASS |  |
| pathological | method-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 26 → 29 ms, start-up 24 ms |
| pathological | iterator-chain: time at 4x | 30 ms | ≤ 2000 ms | PASS |  |
| pathological | iterator-chain: peak RSS at 4x | 42.3 MB | ≤ 200.0 MB | PASS |  |
| pathological | iterator-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 28 → 30 ms, start-up 24 ms |
| pathological | wide-list-literal: time at 4x | 46 ms | ≤ 2000 ms | PASS |  |
| pathological | wide-list-literal: peak RSS at 4x | 48.2 MB | ≤ 200.0 MB | PASS |  |
| pathological | wide-list-literal: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 35 → 46 ms, start-up 24 ms |
| pathological | large-enum-match: time at 4x | 33 ms | ≤ 2000 ms | PASS |  |
| pathological | large-enum-match: peak RSS at 4x | 44.5 MB | ≤ 200.0 MB | PASS |  |
| pathological | large-enum-match: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 32 → 33 ms, start-up 24 ms |
| pathological | deep-generic: time at 4x | 25 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-generic: peak RSS at 4x | 42.1 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-generic: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 25 → 25 ms, start-up 24 ms |
| pathological | question-chain: time at 4x | 30 ms | ≤ 2000 ms | PASS |  |
| pathological | question-chain: peak RSS at 4x | 46.3 MB | ≤ 200.0 MB | PASS |  |
| pathological | question-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 27 → 30 ms, start-up 24 ms |
| pathological | big-file: time at 4x | 117 ms | ≤ 2000 ms | PASS |  |
| pathological | big-file: peak RSS at 4x | 88.3 MB | ≤ 200.0 MB | PASS |  |
| pathological | big-file: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 73 → 117 ms, start-up 24 ms |
| scale | fn-items check | 4.03x | ≤ 5x | PASS | hashes 196146 → 790214 (4.03x, limit 5.00x) |
| scale | fn-items fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | fn-items build | 4.00x | ≤ 5x | PASS | hashes 594748 → 2379939 (4.00x, limit 5.00x) |
| scale | bang-chain check | 4.03x | ≤ 5x | PASS | hashes 189834 → 765026 (4.03x, limit 5.00x) |
| scale | bang-chain fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | bang-chain build | 4.00x | ≤ 5x | PASS | hashes 544955 → 2181775 (4.00x, limit 5.00x) |
| scale | struct-items check | 4.06x | ≤ 5x | PASS | hashes 198560 → 806116 (4.06x, limit 5.00x) |
| scale | struct-items fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | struct-items build | 4.00x | ≤ 5x | PASS | hashes 763829 → 3058037 (4.00x, limit 5.00x) |
| scale | enum-items check | 4.00x | ≤ 5x | PASS | scope_probes 25500 → 102000 (4.00x, limit 5.00x) |
| scale | enum-items fmt | 4.00x | ≤ 5x | PASS | hashes 7576 → 30328 (4.00x, limit 5.00x) |
| scale | enum-items build | 4.00x | ≤ 5x | PASS | hashes 1660670 → 6650852 (4.00x, limit 5.00x) |
| scale | trait-items check | 4.00x | ≤ 5x | PASS | scope_probes 20000 → 80000 (4.00x, limit 5.00x) |
| scale | trait-items fmt | 4.00x | ≤ 5x | PASS | hashes 7576 → 30328 (4.00x, limit 5.00x) |
| scale | trait-items build | 4.00x | ≤ 5x | PASS | hashes 2051685 → 8208944 (4.00x, limit 5.00x) |
| scale | impl-methods check | 4.04x | ≤ 5x | PASS | allocs 212202 → 857784 (4.04x, limit 5.00x) |
| scale | impl-methods fmt | 3.97x | ≤ 5x | PASS | allocs 4045 → 16057 (3.97x, limit 5.00x) |
| scale | impl-methods build | 4.01x | ≤ 5x | PASS | hashes 850925 → 3413540 (4.01x, limit 5.00x) |
| scale | traits-of-one-struct check | 4.00x | ≤ 5x | PASS | scope_probes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | traits-of-one-struct fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | traits-of-one-struct build | 4.00x | ≤ 5x | PASS | scope_probes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | impls-of-one-trait check | 4.01x | ≤ 5x | PASS | allocs 374360 → 1502874 (4.01x, limit 5.00x) |
| scale | impls-of-one-trait fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | impls-of-one-trait build | 4.01x | ≤ 5x | PASS | hashes 1775473 → 7112351 (4.01x, limit 5.00x) |
| scale | operator-impls check | 4.01x | ≤ 5x | PASS | allocs 441229 → 1769430 (4.01x, limit 5.00x) |
| scale | operator-impls fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | operator-impls build | 4.00x | ≤ 5x | PASS | hashes 1776257 → 7107834 (4.00x, limit 5.00x) |
| scale | derive-items check | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | derive-items fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | derive-items build | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | dyn-values check | 4.01x | ≤ 5x | PASS | hashes 837480 → 3354755 (4.01x, limit 5.00x) |
| scale | dyn-values fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | dyn-values build | 4.00x | ≤ 5x | PASS | scope_probes 15500 → 62000 (4.00x, limit 5.00x) |
| scale | consts check | 3.99x | ≤ 5x | PASS | hashes 63293 → 252825 (3.99x, limit 5.00x) |
| scale | consts fmt | 3.89x | ≤ 5x | PASS | allocs 2087 → 8109 (3.89x, limit 5.00x) |
| scale | consts build | 4.00x | ≤ 5x | PASS | loan_queries 4506 → 18006 (4.00x, limit 5.00x) |
| scale | local-items check | 4.00x | ≤ 5x | PASS | scope_probes 21500 → 86000 (4.00x, limit 5.00x) |
| scale | local-items fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | local-items build | 4.00x | ≤ 5x | PASS | hashes 1536478 → 6149056 (4.00x, limit 5.00x) |
| scale | syntax-items check | 4.00x | ≤ 5x | PASS | item_body_checks 1700 → 6800 (4.00x, limit 5.00x) |
| scale | syntax-items fmt | 4.00x | ≤ 5x | PASS | hashes 17960 → 71864 (4.00x, limit 5.00x) |
| scale | syntax-items build | 4.00x | ≤ 5x | PASS | item_body_checks 1700 → 6800 (4.00x, limit 5.00x) |
| scale | struct-chain check | 4.04x | ≤ 5x | PASS | hashes 151218 → 611022 (4.04x, limit 5.00x) |
| scale | struct-chain fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | struct-chain-values check | 4.04x | ≤ 5x | PASS | hashes 116068 → 468928 (4.04x, limit 5.00x) |
| scale | struct-chain-values fmt | 4.02x | ≤ 5x | PASS | hashes 2082 → 8370 (4.02x, limit 5.00x) |
| scale | struct-chain-values build | 4.00x | ≤ 5x | PASS | scope_probes 4900 → 19600 (4.00x, limit 5.00x) |
| scale | modules check | 4.00x | ≤ 5x | PASS | scope_probes 10500 → 42000 (4.00x, limit 5.00x) |
| scale | modules fmt | 4.00x | ≤ 5x | PASS | hashes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | modules build | 4.00x | ≤ 5x | PASS | scope_probes 10500 → 42000 (4.00x, limit 5.00x) |
| scale | use-names check | 4.03x | ≤ 5x | PASS | hashes 216269 → 872029 (4.03x, limit 5.00x) |
| scale | use-names fmt | 4.01x | ≤ 5x | PASS | hashes 3783 → 15159 (4.01x, limit 5.00x) |
| scale | use-names build | 4.00x | ≤ 5x | PASS | scope_probes 10500 → 42000 (4.00x, limit 5.00x) |
| scale | generic-fns check | 4.02x | ≤ 5x | PASS | hashes 304200 → 1222904 (4.02x, limit 5.00x) |
| scale | generic-fns fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | generic-fns build | 4.01x | ≤ 5x | PASS | hashes 1082498 → 4338579 (4.01x, limit 5.00x) |
| scale | generic-params check | 4.13x | ≤ 5x | PASS | hashes 15782 → 65222 (4.13x, limit 5.00x) |
| scale | generic-params fmt | 4.10x | ≤ 10x | PASS | alloc_bytes 358694 → 1471388 (4.10x, limit 10.00x) |
| scale | generic-params build | 4.00x | ≤ 5x | PASS | scope_probes 800 → 3200 (4.00x, limit 5.00x) |
| scale | param-bounds check | 4.01x | ≤ 5x | PASS | allocs 26575 → 106587 (4.01x, limit 5.00x) |
| scale | param-bounds fmt | 4.04x | ≤ 5x | PASS | hashes 616 → 2488 (4.04x, limit 5.00x) |
| scale | param-bounds build | 4.00x | ≤ 5x | PASS | scope_probes 1200 → 4800 (4.00x, limit 5.00x) |
| scale | type-defaults check | 4.00x | ≤ 5x | PASS | scope_probes 31000 → 124000 (4.00x, limit 5.00x) |
| scale | type-defaults fmt | 4.00x | ≤ 5x | PASS | hashes 7576 → 30328 (4.00x, limit 5.00x) |
| scale | type-defaults build | 4.00x | ≤ 5x | PASS | scope_probes 31000 → 124000 (4.00x, limit 5.00x) |
| scale | alias-chain check | 4.00x | ≤ 5x | PASS | scope_probes 6000 → 24000 (4.00x, limit 5.00x) |
| scale | alias-chain fmt | 4.03x | ≤ 5x | PASS | hashes 1234 → 4978 (4.03x, limit 5.00x) |
| scale | alias-chain build | 4.00x | ≤ 5x | PASS | scope_probes 6000 → 24000 (4.00x, limit 5.00x) |
| scale | row-chain check | 4.02x | ≤ 5x | PASS | hashes 222868 → 896812 (4.02x, limit 5.00x) |
| scale | row-chain fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | row-chain build | 4.00x | ≤ 5x | PASS | hashes 662389 → 2651885 (4.00x, limit 5.00x) |
| scale | row-traits check | 4.00x | ≤ 5x | PASS | scope_probes 2200 → 8800 (4.00x, limit 5.00x) |
| scale | row-traits fmt | 4.04x | ≤ 5x | PASS | hashes 616 → 2488 (4.04x, limit 5.00x) |
| scale | row-traits build | 4.00x | ≤ 5x | PASS | scope_probes 2200 → 8800 (4.00x, limit 5.00x) |
| scale | closures check | 4.01x | ≤ 5x | PASS | hashes 161418 → 647002 (4.01x, limit 5.00x) |
| scale | closures fmt | 3.94x | ≤ 5x | PASS | allocs 3061 → 12073 (3.94x, limit 5.00x) |
| scale | closures build | 4.00x | ≤ 5x | PASS | hashes 934165 → 3738060 (4.00x, limit 5.00x) |
| scale | generic-local-fns check | 4.03x | ≤ 5x | PASS | hashes 245077 → 987909 (4.03x, limit 5.00x) |
| scale | generic-local-fns fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | generic-local-fns build | 4.00x | ≤ 5x | PASS | hashes 1216966 → 4870914 (4.00x, limit 5.00x) |
| scale | let-statements check | 4.00x | ≤ 5x | PASS | scope_probes 500 → 2000 (4.00x, limit 5.00x) |
| scale | let-statements fmt | 3.94x | ≤ 5x | PASS | allocs 2554 → 10066 (3.94x, limit 5.00x) |
| scale | let-statements build | 4.09x | ≤ 5x | PASS | hashes 288836 → 1181265 (4.09x, limit 5.00x) |
| scale | matches check | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | matches fmt | 3.97x | ≤ 5x | PASS | allocs 6057 → 24069 (3.97x, limit 5.00x) |
| scale | matches build | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | enum-arms check | 4.01x | ≤ 5x | PASS | hashes 58438 → 234106 (4.01x, limit 5.00x) |
| scale | enum-arms fmt | 3.91x | ≤ 5x | PASS | allocs 1551 → 6065 (3.91x, limit 5.00x) |
| scale | enum-arms build | 4.01x | ≤ 5x | PASS | hashes 239945 → 961473 (4.01x, limit 5.00x) |
| scale | tuple-patterns check | 4.05x | ≤ 5x | PASS | hashes 90489 → 366897 (4.05x, limit 5.00x) |
| scale | tuple-patterns fmt | 3.95x | ≤ 5x | PASS | allocs 3054 → 12066 (3.95x, limit 5.00x) |
| scale | tuple-patterns build | 4.01x | ≤ 5x | PASS | hashes 466698 → 1873717 (4.01x, limit 5.00x) |
| scale | range-patterns check | 4.02x | ≤ 5x | PASS | hashes 255667 → 1028459 (4.02x, limit 5.00x) |
| scale | range-patterns fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | range-patterns build | 4.00x | ≤ 5x | PASS | hashes 1012601 → 4050476 (4.00x, limit 5.00x) |
| scale | wide-struct check | 4.00x | ≤ 5x | PASS | scope_probes 4500 → 18000 (4.00x, limit 5.00x) |
| scale | wide-struct fmt | 3.95x | ≤ 5x | PASS | allocs 2544 → 10056 (3.95x, limit 5.00x) |
| scale | wide-struct build | 4.00x | ≤ 5x | PASS | scope_probes 4500 → 18000 (4.00x, limit 5.00x) |
| scale | call-args check | 4.02x | ≤ 5x | PASS | allocs 4189 → 16850 (4.02x, limit 5.00x) |
| scale | call-args fmt | 4.10x | ≤ 10x | PASS | alloc_bytes 369669 → 1515333 (4.10x, limit 10.00x) |
| scale | call-args build | 4.02x | ≤ 5x | PASS | hashes 24280 → 97684 (4.02x, limit 5.00x) |
| scale | binary-chain check | 4.00x | ≤ 5x | PASS | hashes 2500 → 10000 (4.00x, limit 5.00x) |
| scale | binary-chain fmt | 3.78x | ≤ 5x | PASS | allocs 545 → 2060 (3.78x, limit 5.00x) |
| scale | binary-chain build | 4.04x | ≤ 5x | PASS | hashes 36420 → 147021 (4.04x, limit 5.00x) |
| scale | interpolation check | 4.00x | ≤ 5x | PASS | trait_lookup 2501 → 10001 (4.00x, limit 5.00x) |
| scale | interpolation fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | interpolation build | 4.03x | ≤ 5x | PASS | hashes 4608984 → 18588381 (4.03x, limit 5.00x) |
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
| scale | for-nest check | 5.59x | ≤ 14.5x | PASS | hashes 3674 → 20554 (5.59x, limit 14.50x) |
| scale | for-nest fmt | - | ≤ 14.5x | PASS | no counter reached the floor |
| scale | for-nest build | 4.11x | ≤ 14.5x | PASS | hashes 32384 → 133001 (4.11x, limit 14.50x) |
| scale | while-nest check | 3.87x | ≤ 15.11x | PASS | hashes 1053 → 4077 (3.87x, limit 15.11x) |
| scale | while-nest fmt | - | ≤ 15.11x | PASS | no counter reached the floor |
| scale | while-nest build | 4.00x | ≤ 15.11x | PASS | control 400 → 1600 (4.00x, limit 15.11x) |
| scale | match-nest check | 4.74x | ≤ 16.03x | PASS | hashes 1928 → 9148 (4.74x, limit 16.03x) |
| scale | match-nest fmt | - | ≤ 16.03x | PASS | no counter reached the floor |
| scale | match-nest build | 4.24x | ≤ 16.03x | PASS | hashes 8062 → 34171 (4.24x, limit 16.03x) |
| scale | closure-nest check | 4.07x | ≤ 11.45x | PASS | hashes 2601 → 10579 (4.07x, limit 11.45x) |
| scale | closure-nest fmt | - | ≤ 11.45x | PASS | no counter reached the floor |
| scale | closure-nest build | 7.46x | ≤ 11.45x | PASS | hashes 15993 → 119269 (7.46x, limit 11.45x) |
| scale | option-nest check | 4.18x | ≤ 5x | PASS | hashes 1864 → 7792 (4.18x, limit 5.00x) |
| scale | option-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | option-nest build | 4.10x | ≤ 5x | PASS | hashes 13425 → 55071 (4.10x, limit 5.00x) |
| scale | list-type-nest check | 4.27x | ≤ 5x | PASS | hashes 1224 → 5228 (4.27x, limit 5.00x) |
| scale | list-type-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | list-type-nest build | 4.02x | ≤ 5x | PASS | hashes 6069 → 24409 (4.02x, limit 5.00x) |
| scale | generic-nest check | 4.31x | ≤ 5x | PASS | hashes 1642 → 7069 (4.31x, limit 5.00x) |
| scale | generic-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-nest build | 4.83x | ≤ 5x | PASS | hashes 7622 → 36824 (4.83x, limit 5.00x) |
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
| scale | tuple-nest check | 4.13x | ≤ 5x | PASS | hashes 1954 → 8066 (4.13x, limit 5.00x) |
| scale | tuple-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | tuple-nest build | 4.02x | ≤ 5x | PASS | hashes 13212 → 53074 (4.02x, limit 5.00x) |
| scale | tuple-nest-string check | 4.09x | ≤ 5x | PASS | hashes 1975 → 8087 (4.09x, limit 5.00x) |
| scale | tuple-nest-string fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | tuple-nest-string build | 4.31x | ≤ 5x | PASS | control 406 → 1750 (4.31x, limit 5.00x) |
| scale | if-expr-nest check | 3.74x | ≤ 5x | PASS | hashes 324 → 1212 (3.74x, limit 5.00x) |
| scale | if-expr-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | if-expr-nest build | 3.83x | ≤ 5x | PASS | use_facts 628 → 2404 (3.83x, limit 5.00x) |
| scale | call-nest check | 3.86x | ≤ 5x | PASS | hashes 571 → 2203 (3.86x, limit 5.00x) |
| scale | call-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | call-nest build | 2.89x | ≤ 5x | PASS | hashes 5430 → 15669 (2.89x, limit 5.00x) |
| scale | index-nest check | - | ≤ 5x | PASS | no counter reached the floor |
| scale | index-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | index-nest build | 4.07x | ≤ 5x | PASS | hashes 3292 → 13382 (4.07x, limit 5.00x) |
| scale | fn-nest check | 3.89x | ≤ 13.42x | PASS | hashes 2770 → 10774 (3.89x, limit 13.42x) |
| scale | fn-nest fmt | - | ≤ 13.42x | PASS | no counter reached the floor |
| scale | fn-nest build | 4.00x | ≤ 13.42x | PASS | use_facts 1536 → 6144 (4.00x, limit 13.42x) |
| scale | module-path-nest check | 5.08x | ≤ 14.36x | PASS | hashes 35228 → 178884 (5.08x, limit 14.36x) |
| scale | module-path-nest fmt | 10.02x | ≤ 28.72x | PASS | alloc_bytes 162121 → 1623810 (10.02x, limit 28.72x) |
| scale | module-path-nest build | 6.72x | ≤ 14.36x | PASS | hashes 2099 → 14099 (6.72x, limit 14.36x) |
| scale | coverage: node kinds | 122/122 | 122/122 | PASS | exempt: Error |
| scale | coverage: node kinds repeated | 113/122 | reported | PASS | in no repeat shape: ReturnStmt, RangeExpr, LogicalOrExpr, LogicalAndExpr, BitwiseOrExpr, BitwiseXorExpr, BitwiseAndExpr, ShiftExpr, WhileExpr; exempt: Error |
| scale | coverage: node kinds nested | 59/122 | reported | PASS | in no nest shape: EnumDecl, TraitDecl, ImplDecl, TypeDecl, TestsBlock, Decorator, DefaultValue, ConstParameter, LifetimeParameter, BoundList, WhereClause, WhereBound, TypeDefault, ConstArgument, AssociatedTypeBinding, NamedArgument, EmbeddedField, EnumVariant, VariantSharedData, AssociatedTypeDecl, Derivation, DiscardStmt, BreakStmt, ContinueStmt, UsingStmt, ElseIfClause, MatchGuard, PipeExpr, RefExpr, DerefExpr, PowerExpr, TryExpr, SuspendExpr, PathExpr, TypeArgsExpr, TrailingCallExpr, PlaceholderExpr, MapExpr, MapEntry, SpreadExpr, ComprehensionExpr, ComprehensionFor, ComprehensionIf, ContextExpr, ContextEntry, Interpolation, LiteralPattern, NamedPattern, DataPattern, DataPatternField, SpreadPattern, RangePattern, DynType, ImplType, RefType, UnionType, ParenType, FunctionType, ProjectionType, ContextType, RestType, InferType, MarkerBound; exempt: Error |
| recheck-precision | modules rechecked, private body edit | 1 | ≤ 1 | PASS |  |
| recheck-precision | modules rechecked, public signature edit | 4 | ≤ 3 | FAIL | m004 and its dependents |
| errors-per-run | semantic: 10 mistakes reported once | 10 of 10 | all, once | PASS | 0 reported twice or more; 0 on other lines |
| errors-per-run | mixed: 10 mistakes reported once | 10 of 10 | all, once | PASS | 0 reported twice or more; 0 on other lines |
| diag-location | diagnostics on the mistake's line | 98.6% | ≥ 95.0% | PASS | 68 of 69; misses: operator-line-break@9 |
| fixit-safety | fix-its that add no error | 100.0% | ≥ 100.0% | PASS | 38 of 38 safe |
| fmt | hd fmt, 10k lines | 27 ms | ≤ 200 ms | PASS |  |
| fmt | second hd fmt changes nothing | no change | idempotent | PASS |  |
| check-cost | checked run time / unchecked run time | 1.86x | ≤ 1.30x | FAIL | checked 329 ms, unchecked 176 ms |
| dev-speed | geomean dev / optimized | 1.53x | ≤ 4.00x | PASS | fib 0.96x, sum 1.42x, string-build 1.76x, map 1.23x, sort 2.81x |
| dev-speed | worst case dev / optimized | 2.81x | ≤ 10.00x | PASS | sort |

## Pillar 2

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| resources | warm check, 10k lines: CPU time | 0.0 ms | ≤ 200 ms | PASS |  |
| resources | warm check, 10k lines: peak RSS | 17.3 MB | ≤ 50.0 MB | PASS |  |
| resources | check, small, cold | 0.11 CPU-s, 60.9 MB | completes ≤ 30 s | PASS | wall 124 ms |
| resources | check, small, warm | 0.00 CPU-s, 17.2 MB | completes ≤ 30 s | PASS | wall 6.8 ms |
| resources | test, small, cold | 0.76 CPU-s, 135.5 MB | completes ≤ 30 s | PASS | wall 775 ms |
| resources | test, small, warm | 0.01 CPU-s, 38.2 MB | completes ≤ 30 s | PASS | wall 26 ms |
| resources | build, small, cold | 0.63 CPU-s, 123.1 MB | completes ≤ 30 s | PASS | wall 637 ms |
| resources | build, small, warm | 0.00 CPU-s, 17.4 MB | completes ≤ 30 s | PASS | wall 7.3 ms |
| resources | check, 10k, cold | 0.28 CPU-s, 94.5 MB | completes ≤ 30 s | PASS | wall 287 ms |
| resources | check, 10k, warm | 0.00 CPU-s, 17.3 MB | completes ≤ 30 s | PASS | wall 8.4 ms |
| resources | test, 10k, cold | 1.16 CPU-s, 184.3 MB | completes ≤ 30 s | PASS | wall 1175 ms |
| resources | test, 10k, warm | 0.05 CPU-s, 57.5 MB | completes ≤ 30 s | PASS | wall 55 ms |
| resources | build, 10k, cold | 0.62 CPU-s, 125.0 MB | completes ≤ 30 s | PASS | wall 631 ms |
| resources | build, 10k, warm | 0.00 CPU-s, 17.5 MB | completes ≤ 30 s | PASS | wall 8.6 ms |
| resources | check, 50k, cold | 0.99 CPU-s, 244.4 MB | completes ≤ 150 s | PASS | wall 1006 ms |
| resources | check, 50k, warm | 0.00 CPU-s, 22.8 MB | completes ≤ 150 s | PASS | wall 13 ms |
| resources | test, 50k, cold | 3.02 CPU-s, 408.6 MB | completes ≤ 150 s | PASS | wall 3030 ms |
| resources | test, 50k, warm | 0.17 CPU-s, 117.0 MB | completes ≤ 150 s | PASS | wall 203 ms |
| resources | build, 50k, cold | 0.64 CPU-s, 130.5 MB | completes ≤ 150 s | PASS | wall 655 ms |
| resources | build, 50k, warm | 0.00 CPU-s, 24.6 MB | completes ≤ 150 s | PASS | wall 13 ms |
| long-session | RSS growth, REPL inputs 100 to 1000 | 734.1 MB | ≤ 22.0 MB | FAIL | RSS 105.8 MB at input 100, 839.8 MB at input 1000; build per input 112 ms at 50, 1176 ms at 1000; 4 KiB pages |
| startup | hd --version: wall time | 6.3 ms | ≤ 20 ms | PASS | Timing change ≤10%: noise. |
| startup | hd --version: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: peak RSS | 9.8 MB | ≤ 10.0 MB | PASS |  |
| startup | hd check empty.hd, just written: wall time | 6.4 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: peak RSS | 17.2 MB | ≤ 10.0 MB | FAIL |  |
| startup | hd check empty.hd, settled: wall time | 6.4 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: peak RSS | 17.0 MB | ≤ 10.0 MB | FAIL |  |
| concurrency | p95 latency at N = 4 vs N = 1 | 2.58x | ≤ 1.50x | FAIL | p95 109 ms at N = 1; 4 cores; total CPU 290 ms |
| concurrency | p95 latency at N = 16 vs N = 1 | 3.24x | ≤ 6.00x | PASS | p95 109 ms at N = 1; 4 cores; total CPU 680 ms |
| concurrency | total CPU growth exponent, N = 1 to 16 | 0.57 | &lt; 1.00 (sublinear) | PASS | 140 ms at N = 1, 680 ms at N = 16 |
| disk | artifacts per worktree | 0.0 MB | ≤ 10.0 MB | PASS | 10 files; HD_CACHE 15.5 MB, shared per user, not counted |
| disk | toolchain, once per machine | 35.3 MB | recorded, no target | PASS | toolchain files: /home/runner/work/hd-lang/hd-lang/target/dist/hd |
| parallel-speedup | speedup, 50k lines, 4 threads vs 1 | 2.03x | ≥ 2.40x | FAIL | by --jobs |
| cache-contention | dependency cache, 8 concurrent fetches: no corruption | intact | no corruption | PASS |  |
| cache-contention | dependency cache, 8 concurrent fetches: fetched once | 16 | ≤ 2, one check's connections | FAIL | connections to the remote |
| cache-contention | compilation cache, 8 concurrent checks: no corruption | intact | no corruption | PASS |  |
| cache-contention | compilation cache, 8 concurrent checks: written once | 337 files | the files of one check's cache | FAIL | one check alone: 36 files |
| cache-growth | cache size after 100 edits, cap 5 MB | 13.5 MB | ≤ 5.0 MB | FAIL | cap set by HD_CACHE_MAX_SIZE |
| io-per-check | source files read, warm check after one edit | 1 | ≤ 1 | PASS | 80 stat'ed; 79 source files; edited src/m039.hd |
| fetch-dedup | connections to the remote, 4 worktrees | 2 | = the first worktree's | PASS | the first worktree's: 2 |

## Pillar 3

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| proptest-perf | property cases per second | 95k/s | ≥ 100k/s | FAIL | 6000 extra cases took 63 ms; hd test, median of 3 |
| proptest-perf | time to shrink a known failure | 3.7 ms | ≤ 1000 ms | PASS | shrink=500 minus shrink=0, median of 3 |
| unit-test-perf | 1,000 unit tests, warm | 53 ms | ≤ 1000 ms | PASS | the run reports 1000 of 1000 passed |
| unit-test-perf | overhead per unit test | 0.0 ms | ≤ 1.0 ms | PASS | 100 tests: 21 ms |
| integration-test-perf | setup per integration test program | 6.0 ms | ≤ 20 ms | PASS | 10 programs: 77 ms for 21 tests, 3.7 ms per test |
| integration-test-perf | total time growth in programs | 0.837 | exponent &lt; 1 (sublinear) | PASS | beyond the 0-program run: 16 ms at 2, 63 ms at 10 programs |
| integration-test-perf | cost per doc test | 3.9 ms | ≤ 20 ms | PASS | 10 doc tests: 54 ms; the run reports 11 of 11 passed |
| runtime | geomean hd / Node | 0.44x | ≤ 1.50x | PASS | 5 cases |
| runtime | fib: hd / Node | 0.76x | ≤ 3.00x | PASS | hd 6.1 ms (p10 6.1, p90 6.1), Node 8.1 ms, Python 79 ms; release build, run as hd run |
| runtime | sum: hd / Node | 0.13x | ≤ 3.00x | PASS | hd 5.5 ms (p10 5.4, p90 5.5), Node 43 ms, Python 237 ms; release build, run as hd run |
| runtime | string-build: hd / Node | 0.55x | ≤ 3.00x | PASS | hd 2.7 ms (p10 2.7, p90 2.9), Node 4.9 ms, Python 11 ms; release build, run as hd run |
| runtime | map: hd / Node | 0.71x | ≤ 3.00x | PASS | hd 4.2 ms (p10 4.1, p90 4.3), Node 5.9 ms, Python 15 ms; release build, run as hd run |
| runtime | sort: hd / Node | 0.43x | ≤ 3.00x | PASS | hd 8.0 ms (p10 8.0, p90 8.1), Node 19 ms, Python 15 ms; release build, run as hd run |
| allocations | counted loop, bytes per iteration | - | 0 allocations (&lt; 1 B/iter) | N/A | not supported by this hd: the program does not run on Node, so V8 heap statistics are out of reach, and no other allocation counter is known |
| allocations | list loop, bytes per iteration | - | 0 allocations (&lt; 1 B/iter) | N/A | not supported by this hd: the program does not run on Node, so V8 heap statistics are out of reach, and no other allocation counter is known |
| allocations | map loop, bytes per iteration | - | 0 allocations (&lt; 1 B/iter) | N/A | not supported by this hd: the program does not run on Node, so V8 heap statistics are out of reach, and no other allocation counter is known |
| allocations | iterator chain, bytes per iteration | - | ≤ 1 allocation (≤ 32 B/iter) | N/A | not supported by this hd: the program does not run on Node, so V8 heap statistics are out of reach, and no other allocation counter is known |
| size-startup-heap | tiny program, release Wasm size | - | ≤ 2048 B | N/A | not supported by this hd: the build wrote no .wasm file (release build, run as hd run) |
| size-startup-heap | tiny program, start to first output | 7.1 ms | ≤ 5.0 ms | FAIL | release build, run as hd run Timing change ≤10%: noise. |
| size-startup-heap | peak heap, map: hd / Node | 0.56x | ≤ 2.00x | PASS | hd +7.8 MB, Node +13.9 MB over an empty program |
| size-startup-heap | peak heap, string-build: hd / Node | 0.17x | ≤ 2.00x | PASS | hd +3.4 MB, Node +19.8 MB over an empty program |
| host-call-overhead | Console println, per call | 2.4 µs | ≤ 1.0 µs | FAIL | 100000 calls; release build, run as hd run |
| host-call-overhead | Fs read_text!, per call | 9.3 µs | ≤ 10 µs | PASS | 10000 calls; release build, run as hd run Timing change ≤10%: noise. |
| host-call-overhead | serde boundary (list_dir!), per call | 16 µs | ≤ 5.0 µs | FAIL | 10000 calls; release build, run as hd run |
| suspension-overhead | await of a ready value, per await | 0.00 ns | ≤ 100 ns | PASS | -0.14 ns per iteration; release build, run as hd run |
| suspension-overhead | all! of two ready tasks, throughput | 12.1M/s | ≥ 1.0M/s | PASS | 165 ns per iteration; release build, run as hd run |
| suspension-overhead | race! of two ready tasks, throughput | 9.3M/s | ≥ 1.0M/s | PASS | 214 ns per iteration; release build, run as hd run |
| serde-throughput | JSON encode, hd / Node MB/s | 0.13x | ≥ 0.50x | FAIL | hd 82 MB/s (45488 B document), Node 616 MB/s; release build, run as hd run |
| serde-throughput | JSON decode, hd / Node MB/s | 0.17x | ≥ 0.50x | FAIL | hd 39 MB/s (45488 B document), Node 230 MB/s; release build, run as hd run |
| text-throughput | string build, hd / Node MB/s | 2.92x | ≥ 0.50x | PASS | hd 413 MB/s, Node 141 MB/s; 100000 words, 1088890 bytes per text; hd StringBuilder, Node Array.join; release build, run as hd run |
| text-throughput | split, hd / Node MB/s | 0.85x | ≥ 0.50x | PASS | hd 367 MB/s, Node 430 MB/s; 100000 words, 1088890 bytes per text; release build, run as hd run |
| text-throughput | regex find_all, hd / Node MB/s | 0.54x | ≥ 0.50x | PASS | hd 63 MB/s, Node 116 MB/s; 100000 words, 1088890 bytes per text; release build, run as hd run |
| dead-code | Wasm bytes per 1,000 lines | - | ≤ 10240 B | FAIL | the build wrote no file to measure (release build, run as hd run) |
| dead-code | no unused std in the program | - | none | FAIL | the build wrote no file to measure (release build, run as hd run) |
| long-run-memory | RSS growth after warm-up, 1 min | 0.0 MB | ≤ 10.0 MB | PASS | 17488000 requests; RSS 36.5 MB after warm-up, 36.5 MB at the end; release build, run as hd run |

## Correctness gate

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| conformance | pass rate, known failures excluded | 100.0% | ≥ 100.0% | PASS | 9911 of 9911 unlisted cases passed |
| conformance | listed known failures | 0 | ≤ 0 | PASS | KNOWN_FAILURES.tsv |
| incremental-soundness | incremental equals clean, after each edit | 100.0% | ≥ 100.0% | PASS | 20 of 20 runs matched over 16 edits |

## Recent runs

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
