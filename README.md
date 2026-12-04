# Daily goal metrics

Finished: 2026-12-04T12:21:43.180Z. Commit: 0ca65ced9081d084a3d124342eb9d57b6acad23a.
Machine: ubuntu-latest, 4 CPUs (AMD EPYC 9V74 80-Core Processor).
Compiler: target/dist/hd.

292 passed, 21 failed, 5 n/a.

Timing movements of 10% or less are flagged as noise, not regressions.

## Changed since the previous run

- edit-latency: p50 check after an edit: pass 25 ms → pass 28 ms
- cold-check: median cold check, 10k lines: pass 288 ms → pass 195 ms
- pathological: overlapping-from: peak RSS at 4x: pass 48.4 MB → pass 74.0 MB
- pathological: deep-blocks: peak RSS at 4x: pass 42.1 MB → pass 63.2 MB
- pathological: deep-parens: time at 4x: pass 24 ms → pass 31 ms
- pathological: deep-parens: peak RSS at 4x: pass 42.1 MB → pass 61.3 MB
- pathological: method-chain: time at 4x: pass 29 ms → pass 37 ms
- pathological: method-chain: peak RSS at 4x: pass 42.4 MB → pass 63.5 MB
- pathological: iterator-chain: time at 4x: pass 30 ms → pass 34 ms
- pathological: iterator-chain: peak RSS at 4x: pass 42.3 MB → pass 61.5 MB
- pathological: wide-list-literal: time at 4x: pass 46 ms → pass 52 ms
- pathological: wide-list-literal: peak RSS at 4x: pass 48.2 MB → pass 65.8 MB
- pathological: large-enum-match: peak RSS at 4x: pass 44.5 MB → pass 65.3 MB
- pathological: deep-generic: peak RSS at 4x: pass 42.1 MB → pass 61.7 MB
- pathological: question-chain: time at 4x: pass 30 ms → pass 37 ms
- pathological: question-chain: peak RSS at 4x: pass 46.3 MB → pass 69.2 MB
- pathological: big-file: peak RSS at 4x: pass 88.3 MB → pass 113.2 MB
- fmt: hd fmt, 10k lines: pass 27 ms → pass 30 ms
- resources: warm check, 10k lines: peak RSS: pass 17.3 MB → pass 25.5 MB
- startup: hd --version: wall time: pass 6.3 ms → pass 4.3 ms
- startup: hd check empty.hd, settled: wall time: pass 6.4 ms → pass 5.6 ms
- concurrency: p95 latency at N = 4 vs N = 1: fail 2.58x → fail 1.80x
- concurrency: p95 latency at N = 16 vs N = 1: pass 3.24x → pass 3.72x
- concurrency: total CPU growth exponent, N = 1 to 16: pass 0.57 → pass 0.66
- proptest-perf: time to shrink a known failure: pass 3.7 ms → pass 1.4 ms
- size-startup-heap: tiny program, start to first output: fail 7.1 ms → fail 5.9 ms
- size-startup-heap: peak heap, map: hd / Node: pass 0.56x → pass 0.50x
- size-startup-heap: peak heap, string-build: hd / Node: pass 0.17x → pass 0.15x
- suspension-overhead: await of a ready value, per await: pass 0.00 ns → pass 0.92 ns
- text-throughput: string build, hd / Node MB/s: pass 2.92x → pass 2.26x

## Pillar 1

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| edit-latency | p50 check after an edit | 28 ms | ≤ 50 ms | PASS |  |
| edit-latency | p95 check after an edit | 31 ms | ≤ 200 ms | PASS | Timing change ≤10%: noise. |
| cold-check | median cold check, 10k lines | 195 ms | ≤ 1000 ms | PASS |  |
| test-latency | median edit-then-test | 98 ms | ≤ 300 ms | PASS | Timing change ≤10%: noise. |
| mistakes | programs with exactly one diagnostic | 100.0% | ≥ 95.0% | PASS | 68 of 68 |
| mistakes | one diagnostic with the expected code | 100.0% | ≥ 95.0% | PASS | 68 of 68 |
| mistakes | fix-it makes hd check pass | 52.9% | ≥ 80.0% | FAIL | 36 of 68 resolved; 36 offered a fix-it |
| mistakes | largest diagnostic text (bytes / 4) | 74 tokens | ≤ 60 tokens | FAIL | largest: interpolate-optional; median 34 tokens, 134 B; 63 of 68 within |
| mistakes | largest diagnostic JSON (bytes / 4) | 197 tokens | ≤ 60 tokens | FAIL | largest: interpolate-optional, 787 B; median 75 tokens, 297 B; 68 diagnostics |
| answer-size | hd doc of a data type | 153 B | ≤ 1000 B | PASS |  |
| answer-size | one failing hd test, text | 319 B | ≤ 800 B | PASS |  |
| answer-size | one failing test, JSON object | 139 B | ≤ 400 B | PASS |  |
| answer-size | one diagnostic, JSON object | 159 B | ≤ 600 B | PASS |  |
| determinism | inputs with byte-identical output | 8 of 8 | all identical | PASS |  |
| pathological | overlapping-from: time at 4x | 48 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | overlapping-from: peak RSS at 4x | 74.0 MB | ≤ 200.0 MB | PASS |  |
| pathological | overlapping-from: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 46 → 48 ms, start-up 25 ms |
| pathological | deep-blocks: time at 4x | 26 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | deep-blocks: peak RSS at 4x | 63.2 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-blocks: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 24 → 26 ms, start-up 25 ms |
| pathological | deep-parens: time at 4x | 31 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-parens: peak RSS at 4x | 61.3 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-parens: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 31 → 31 ms, start-up 25 ms |
| pathological | method-chain: time at 4x | 37 ms | ≤ 2000 ms | PASS |  |
| pathological | method-chain: peak RSS at 4x | 63.5 MB | ≤ 200.0 MB | PASS |  |
| pathological | method-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 29 → 37 ms, start-up 25 ms |
| pathological | iterator-chain: time at 4x | 34 ms | ≤ 2000 ms | PASS |  |
| pathological | iterator-chain: peak RSS at 4x | 61.5 MB | ≤ 200.0 MB | PASS |  |
| pathological | iterator-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 30 → 34 ms, start-up 25 ms |
| pathological | wide-list-literal: time at 4x | 52 ms | ≤ 2000 ms | PASS |  |
| pathological | wide-list-literal: peak RSS at 4x | 65.8 MB | ≤ 200.0 MB | PASS |  |
| pathological | wide-list-literal: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 36 → 52 ms, start-up 25 ms |
| pathological | large-enum-match: time at 4x | 35 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | large-enum-match: peak RSS at 4x | 65.3 MB | ≤ 200.0 MB | PASS |  |
| pathological | large-enum-match: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 28 → 35 ms, start-up 25 ms |
| pathological | deep-generic: time at 4x | 25 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-generic: peak RSS at 4x | 61.7 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-generic: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 29 → 25 ms, start-up 25 ms |
| pathological | question-chain: time at 4x | 37 ms | ≤ 2000 ms | PASS |  |
| pathological | question-chain: peak RSS at 4x | 69.2 MB | ≤ 200.0 MB | PASS |  |
| pathological | question-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 29 → 37 ms, start-up 25 ms |
| pathological | big-file: time at 4x | 116 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | big-file: peak RSS at 4x | 113.2 MB | ≤ 200.0 MB | PASS |  |
| pathological | big-file: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 71 → 116 ms, start-up 25 ms |
| scale | fn-items check | 4.02x | ≤ 5x | PASS | hashes 185070 → 744194 (4.02x, limit 5.00x) |
| scale | fn-items fmt | 3.94x | ≤ 5x | PASS | allocs 3069 → 12083 (3.94x, limit 5.00x) |
| scale | fn-items build | 4.00x | ≤ 5x | PASS | scope_probes 10500 → 42000 (4.00x, limit 5.00x) |
| scale | bang-chain check | 4.02x | ≤ 5x | PASS | hashes 178982 → 719006 (4.02x, limit 5.00x) |
| scale | bang-chain fmt | 3.92x | ≤ 5x | PASS | allocs 2057 → 8071 (3.92x, limit 5.00x) |
| scale | bang-chain build | 4.00x | ≤ 5x | PASS | scope_probes 10500 → 42000 (4.00x, limit 5.00x) |
| scale | struct-items check | 4.05x | ≤ 5x | PASS | hashes 188428 → 763760 (4.05x, limit 5.00x) |
| scale | struct-items fmt | 3.95x | ≤ 5x | PASS | allocs 4066 → 16080 (3.95x, limit 5.00x) |
| scale | struct-items build | 4.00x | ≤ 5x | PASS | scope_probes 9500 → 38000 (4.00x, limit 5.00x) |
| scale | enum-items check | 4.00x | ≤ 5x | PASS | allocs 464258 → 1857105 (4.00x, limit 5.00x) |
| scale | enum-items fmt | 3.97x | ≤ 5x | PASS | allocs 7580 → 30094 (3.97x, limit 5.00x) |
| scale | enum-items build | 4.01x | ≤ 5x | PASS | hashes 1633667 → 6545229 (4.01x, limit 5.00x) |
| scale | trait-items check | 4.00x | ≤ 5x | PASS | allocs 524627 → 2099886 (4.00x, limit 5.00x) |
| scale | trait-items fmt | 3.96x | ≤ 5x | PASS | allocs 5578 → 22092 (3.96x, limit 5.00x) |
| scale | trait-items build | 4.00x | ≤ 5x | PASS | hashes 2017779 → 8073708 (4.00x, limit 5.00x) |
| scale | impl-methods check | 4.05x | ≤ 5x | PASS | allocs 215603 → 873320 (4.05x, limit 5.00x) |
| scale | impl-methods fmt | 3.97x | ≤ 5x | PASS | allocs 4045 → 16057 (3.97x, limit 5.00x) |
| scale | impl-methods build | 4.00x | ≤ 5x | PASS | allocs 719527 → 2881206 (4.00x, limit 5.00x) |
| scale | traits-of-one-struct check | 4.01x | ≤ 5x | PASS | allocs 399061 → 1599568 (4.01x, limit 5.00x) |
| scale | traits-of-one-struct fmt | 3.95x | ≤ 5x | PASS | allocs 4066 → 16080 (3.95x, limit 5.00x) |
| scale | traits-of-one-struct build | 4.00x | ≤ 5x | PASS | scope_probes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | impls-of-one-trait check | 4.02x | ≤ 5x | PASS | allocs 374384 → 1504482 (4.02x, limit 5.00x) |
| scale | impls-of-one-trait fmt | 3.96x | ≤ 5x | PASS | allocs 4559 → 18073 (3.96x, limit 5.00x) |
| scale | impls-of-one-trait build | 4.01x | ≤ 5x | PASS | hashes 1756597 → 7035523 (4.01x, limit 5.00x) |
| scale | operator-impls check | 4.02x | ≤ 5x | PASS | allocs 439951 → 1766753 (4.02x, limit 5.00x) |
| scale | operator-impls fmt | 3.97x | ≤ 5x | PASS | allocs 7574 → 30088 (3.97x, limit 5.00x) |
| scale | operator-impls build | 4.00x | ≤ 5x | PASS | hashes 1755379 → 7028860 (4.00x, limit 5.00x) |
| scale | derive-items check | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | derive-items fmt | 3.97x | ≤ 5x | PASS | allocs 8073 → 32087 (3.97x, limit 5.00x) |
| scale | derive-items build | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | dyn-values check | 4.01x | ≤ 5x | PASS | allocs 469208 → 1880885 (4.01x, limit 5.00x) |
| scale | dyn-values fmt | 3.97x | ≤ 5x | PASS | allocs 5060 → 20074 (3.97x, limit 5.00x) |
| scale | dyn-values build | 4.00x | ≤ 5x | PASS | scope_probes 15500 → 62000 (4.00x, limit 5.00x) |
| scale | consts check | 4.03x | ≤ 5x | PASS | hashes 60957 → 245945 (4.03x, limit 5.00x) |
| scale | consts fmt | 3.92x | ≤ 5x | PASS | allocs 2061 → 8075 (3.92x, limit 5.00x) |
| scale | consts build | 4.00x | ≤ 5x | PASS | local_probes 500 → 2000 (4.00x, limit 5.00x) |
| scale | local-items check | 4.00x | ≤ 5x | PASS | scope_probes 21500 → 86000 (4.00x, limit 5.00x) |
| scale | local-items fmt | 3.97x | ≤ 5x | PASS | allocs 7077 → 28091 (3.97x, limit 5.00x) |
| scale | local-items build | 4.00x | ≤ 5x | PASS | hashes 1520763 → 6088549 (4.00x, limit 5.00x) |
| scale | syntax-items check | 4.00x | ≤ 5x | PASS | item_body_checks 1700 → 6800 (4.00x, limit 5.00x) |
| scale | syntax-items fmt | 3.99x | ≤ 5x | PASS | allocs 21381 → 85295 (3.99x, limit 5.00x) |
| scale | syntax-items build | 4.00x | ≤ 5x | PASS | item_body_checks 1700 → 6800 (4.00x, limit 5.00x) |
| scale | struct-chain check | 4.03x | ≤ 5x | PASS | hashes 141086 → 568666 (4.03x, limit 5.00x) |
| scale | struct-chain fmt | 3.77x | ≤ 5x | PASS | allocs 546 → 2060 (3.77x, limit 5.00x) |
| scale | struct-chain-values check | 4.06x | ≤ 5x | PASS | hashes 109625 → 445053 (4.06x, limit 5.00x) |
| scale | struct-chain-values fmt | 3.89x | ≤ 5x | PASS | allocs 1145 → 4459 (3.89x, limit 5.00x) |
| scale | struct-chain-values build | 4.00x | ≤ 5x | PASS | scope_probes 4900 → 19600 (4.00x, limit 5.00x) |
| scale | modules check | 4.00x | ≤ 5x | PASS | scope_probes 10500 → 42000 (4.00x, limit 5.00x) |
| scale | modules fmt | 4.00x | ≤ 5x | PASS | allocs 43562 → 174078 (4.00x, limit 5.00x) |
| scale | modules build | 4.00x | ≤ 5x | PASS | hashes 1302614 → 5214375 (4.00x, limit 5.00x) |
| scale | use-names check | 4.02x | ≤ 5x | PASS | hashes 198961 → 798953 (4.02x, limit 5.00x) |
| scale | use-names fmt | 3.87x | ≤ 5x | PASS | allocs 3146 → 12172 (3.87x, limit 5.00x) |
| scale | use-names build | 4.00x | ≤ 5x | PASS | scope_probes 10500 → 42000 (4.00x, limit 5.00x) |
| scale | generic-fns check | 4.02x | ≤ 5x | PASS | hashes 288811 → 1160371 (4.02x, limit 5.00x) |
| scale | generic-fns fmt | 3.96x | ≤ 5x | PASS | allocs 5571 → 22085 (3.96x, limit 5.00x) |
| scale | generic-fns build | 4.00x | ≤ 5x | PASS | hashes 1064175 → 4258780 (4.00x, limit 5.00x) |
| scale | generic-params check | 4.14x | ≤ 5x | PASS | hashes 15724 → 65108 (4.14x, limit 5.00x) |
| scale | generic-params fmt | 4.10x | ≤ 10x | PASS | alloc_bytes 358694 → 1471388 (4.10x, limit 10.00x) |
| scale | generic-params build | 4.00x | ≤ 5x | PASS | scope_probes 800 → 3200 (4.00x, limit 5.00x) |
| scale | param-bounds check | 4.06x | ≤ 5x | PASS | allocs 25691 → 104413 (4.06x, limit 5.00x) |
| scale | param-bounds fmt | 3.81x | ≤ 5x | PASS | allocs 539 → 2053 (3.81x, limit 5.00x) |
| scale | param-bounds build | 4.01x | ≤ 5x | PASS | allocs 36671 → 147073 (4.01x, limit 5.00x) |
| scale | type-defaults check | 4.00x | ≤ 5x | PASS | allocs 680735 → 2724132 (4.00x, limit 5.00x) |
| scale | type-defaults fmt | 3.97x | ≤ 5x | PASS | allocs 8079 → 32093 (3.97x, limit 5.00x) |
| scale | type-defaults build | 4.00x | ≤ 5x | PASS | scope_probes 31000 → 124000 (4.00x, limit 5.00x) |
| scale | alias-chain check | 4.01x | ≤ 5x | PASS | hashes 117641 → 471432 (4.01x, limit 5.00x) |
| scale | alias-chain fmt | 4.03x | ≤ 10x | PASS | alloc_bytes 2244006 → 9047119 (4.03x, limit 10.00x) |
| scale | alias-chain build | 4.00x | ≤ 5x | PASS | scope_probes 6000 → 24000 (4.00x, limit 5.00x) |
| scale | row-chain check | 4.01x | ≤ 5x | PASS | hashes 211960 → 850680 (4.01x, limit 5.00x) |
| scale | row-chain fmt | 3.95x | ≤ 5x | PASS | allocs 3058 → 12072 (3.95x, limit 5.00x) |
| scale | row-chain build | 4.00x | ≤ 5x | PASS | scope_probes 17000 → 68000 (4.00x, limit 5.00x) |
| scale | row-traits check | 4.00x | ≤ 5x | PASS | scope_probes 2200 → 8800 (4.00x, limit 5.00x) |
| scale | row-traits fmt | 3.78x | ≤ 5x | PASS | allocs 545 → 2059 (3.78x, limit 5.00x) |
| scale | row-traits build | 4.00x | ≤ 5x | PASS | scope_probes 2200 → 8800 (4.00x, limit 5.00x) |
| scale | closures check | 4.02x | ≤ 5x | PASS | hashes 161240 → 648336 (4.02x, limit 5.00x) |
| scale | closures fmt | 3.94x | ≤ 5x | PASS | allocs 3061 → 12073 (3.94x, limit 5.00x) |
| scale | closures build | 4.00x | ≤ 5x | PASS | scope_probes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | generic-local-fns check | 4.02x | ≤ 5x | PASS | hashes 235035 → 945223 (4.02x, limit 5.00x) |
| scale | generic-local-fns fmt | 3.96x | ≤ 5x | PASS | allocs 5064 → 20078 (3.96x, limit 5.00x) |
| scale | generic-local-fns build | 4.00x | ≤ 5x | PASS | scope_probes 4500 → 18000 (4.00x, limit 5.00x) |
| scale | let-statements check | 4.01x | ≤ 5x | PASS | hashes 34350 → 137866 (4.01x, limit 5.00x) |
| scale | let-statements fmt | 3.94x | ≤ 5x | PASS | allocs 2554 → 10066 (3.94x, limit 5.00x) |
| scale | let-statements build | 4.09x | ≤ 5x | PASS | hashes 287510 → 1176143 (4.09x, limit 5.00x) |
| scale | matches check | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | matches fmt | 3.97x | ≤ 5x | PASS | allocs 6057 → 24069 (3.97x, limit 5.00x) |
| scale | matches build | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | enum-arms check | 4.06x | ≤ 5x | PASS | hashes 58102 → 235674 (4.06x, limit 5.00x) |
| scale | enum-arms fmt | 3.91x | ≤ 5x | PASS | allocs 1551 → 6065 (3.91x, limit 5.00x) |
| scale | enum-arms build | 4.00x | ≤ 5x | PASS | scope_probes 5000 → 20000 (4.00x, limit 5.00x) |
| scale | tuple-patterns check | 4.06x | ≤ 5x | PASS | hashes 90321 → 367121 (4.06x, limit 5.00x) |
| scale | tuple-patterns fmt | 3.95x | ≤ 5x | PASS | allocs 3054 → 12066 (3.95x, limit 5.00x) |
| scale | tuple-patterns build | 4.02x | ≤ 5x | PASS | hashes 463935 → 1863026 (4.02x, limit 5.00x) |
| scale | range-patterns check | 4.02x | ≤ 5x | PASS | hashes 244479 → 982103 (4.02x, limit 5.00x) |
| scale | range-patterns fmt | 3.97x | ≤ 5x | PASS | allocs 6074 → 24088 (3.97x, limit 5.00x) |
| scale | range-patterns build | 4.00x | ≤ 5x | PASS | scope_probes 10500 → 42000 (4.00x, limit 5.00x) |
| scale | wide-struct check | 4.01x | ≤ 5x | PASS | hashes 43743 → 175335 (4.01x, limit 5.00x) |
| scale | wide-struct fmt | 3.95x | ≤ 5x | PASS | allocs 2544 → 10056 (3.95x, limit 5.00x) |
| scale | wide-struct build | 4.00x | ≤ 5x | PASS | scope_probes 4500 → 18000 (4.00x, limit 5.00x) |
| scale | call-args check | 4.13x | ≤ 5x | PASS | allocs 4081 → 16837 (4.13x, limit 5.00x) |
| scale | call-args fmt | 4.10x | ≤ 10x | PASS | alloc_bytes 369669 → 1515333 (4.10x, limit 10.00x) |
| scale | call-args build | 4.03x | ≤ 5x | PASS | hashes 24280 → 97740 (4.03x, limit 5.00x) |
| scale | binary-chain check | 4.00x | ≤ 5x | PASS | hashes 2500 → 10000 (4.00x, limit 5.00x) |
| scale | binary-chain fmt | 3.78x | ≤ 5x | PASS | allocs 545 → 2060 (3.78x, limit 5.00x) |
| scale | binary-chain build | 4.04x | ≤ 5x | PASS | hashes 36420 → 147021 (4.04x, limit 5.00x) |
| scale | interpolation check | 4.00x | ≤ 5x | PASS | trait_lookup 2501 → 10001 (4.00x, limit 5.00x) |
| scale | interpolation fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | interpolation build | 4.03x | ≤ 5x | PASS | hashes 4597329 → 18541722 (4.03x, limit 5.00x) |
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
| scale | if-nest build | 4.08x | ≤ 15.11x | PASS | hashes 6572 → 26823 (4.08x, limit 15.11x) |
| scale | block-nest check | 3.94x | ≤ 15.29x | PASS | hashes 832 → 3280 (3.94x, limit 15.29x) |
| scale | block-nest fmt | - | ≤ 15.29x | PASS | no counter reached the floor |
| scale | block-nest build | 4.04x | ≤ 15.29x | PASS | hashes 7101 → 28723 (4.04x, limit 15.29x) |
| scale | for-nest check | 5.58x | ≤ 14.5x | PASS | hashes 3674 → 20498 (5.58x, limit 14.50x) |
| scale | for-nest fmt | - | ≤ 14.5x | PASS | no counter reached the floor |
| scale | for-nest build | 4.07x | ≤ 14.5x | PASS | hashes 32523 → 132524 (4.07x, limit 14.50x) |
| scale | while-nest check | 3.87x | ≤ 15.11x | PASS | hashes 1053 → 4077 (3.87x, limit 15.11x) |
| scale | while-nest fmt | - | ≤ 15.11x | PASS | no counter reached the floor |
| scale | while-nest build | 4.00x | ≤ 15.11x | PASS | control 400 → 1600 (4.00x, limit 15.11x) |
| scale | match-nest check | 4.83x | ≤ 16.03x | PASS | hashes 1872 → 9036 (4.83x, limit 16.03x) |
| scale | match-nest fmt | - | ≤ 16.03x | PASS | no counter reached the floor |
| scale | match-nest build | 4.22x | ≤ 16.03x | PASS | hashes 8078 → 34055 (4.22x, limit 16.03x) |
| scale | closure-nest check | 4.11x | ≤ 11.45x | PASS | hashes 2546 → 10452 (4.11x, limit 11.45x) |
| scale | closure-nest fmt | - | ≤ 11.45x | PASS | no counter reached the floor |
| scale | closure-nest build | 7.50x | ≤ 11.45x | PASS | hashes 15888 → 119179 (7.50x, limit 11.45x) |
| scale | option-nest check | 4.18x | ≤ 5x | PASS | hashes 1864 → 7792 (4.18x, limit 5.00x) |
| scale | option-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | option-nest build | 4.10x | ≤ 5x | PASS | hashes 13447 → 55092 (4.10x, limit 5.00x) |
| scale | list-type-nest check | 4.27x | ≤ 5x | PASS | hashes 1224 → 5230 (4.27x, limit 5.00x) |
| scale | list-type-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | list-type-nest build | 4.02x | ≤ 5x | PASS | hashes 6076 → 24410 (4.02x, limit 5.00x) |
| scale | generic-nest check | 4.31x | ≤ 5x | PASS | hashes 1641 → 7074 (4.31x, limit 5.00x) |
| scale | generic-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-nest build | 4.80x | ≤ 5x | PASS | hashes 7662 → 36748 (4.80x, limit 5.00x) |
| scale | paren-nest check | 3.72x | ≤ 5x | PASS | allocs 359 → 1337 (3.72x, limit 5.00x) |
| scale | paren-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | paren-nest build | 3.82x | ≤ 5x | PASS | allocs 909 → 3476 (3.82x, limit 5.00x) |
| scale | arith-nest check | 4.00x | ≤ 5x | PASS | hashes 440 → 1760 (4.00x, limit 5.00x) |
| scale | arith-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | arith-nest build | 4.17x | ≤ 5x | PASS | hashes 7570 → 31563 (4.17x, limit 5.00x) |
| scale | bool-nest check | 3.95x | ≤ 5x | PASS | hashes 391 → 1543 (3.95x, limit 5.00x) |
| scale | bool-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | bool-nest build | 4.08x | ≤ 5x | PASS | use_facts 927 → 3783 (4.08x, limit 5.00x) |
| scale | bit-nest check | 3.99x | ≤ 5x | PASS | hashes 820 → 3268 (3.99x, limit 5.00x) |
| scale | bit-nest fmt | 5.82x | ≤ 10x | PASS | alloc_bytes 209577 → 1219426 (5.82x, limit 10.00x) |
| scale | bit-nest build | 4.24x | ≤ 5x | PASS | hashes 11197 → 47461 (4.24x, limit 5.00x) |
| scale | tuple-nest check | 4.07x | ≤ 5x | PASS | hashes 1954 → 7954 (4.07x, limit 5.00x) |
| scale | tuple-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | tuple-nest build | 4.01x | ≤ 5x | PASS | hashes 13197 → 52926 (4.01x, limit 5.00x) |
| scale | tuple-nest-string check | 4.04x | ≤ 5x | PASS | hashes 1975 → 7975 (4.04x, limit 5.00x) |
| scale | tuple-nest-string fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | tuple-nest-string build | 4.31x | ≤ 5x | PASS | control 406 → 1750 (4.31x, limit 5.00x) |
| scale | if-expr-nest check | 3.74x | ≤ 5x | PASS | hashes 324 → 1212 (3.74x, limit 5.00x) |
| scale | if-expr-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | if-expr-nest build | 3.84x | ≤ 5x | PASS | use_facts 677 → 2597 (3.84x, limit 5.00x) |
| scale | call-nest check | 3.86x | ≤ 5x | PASS | hashes 571 → 2203 (3.86x, limit 5.00x) |
| scale | call-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | call-nest build | 2.89x | ≤ 5x | PASS | hashes 5442 → 15729 (2.89x, limit 5.00x) |
| scale | index-nest check | - | ≤ 5x | PASS | no counter reached the floor |
| scale | index-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | index-nest build | 4.07x | ≤ 5x | PASS | hashes 3292 → 13382 (4.07x, limit 5.00x) |
| scale | fn-nest check | 3.97x | ≤ 13.42x | PASS | hashes 2714 → 10774 (3.97x, limit 13.42x) |
| scale | fn-nest fmt | - | ≤ 13.42x | PASS | no counter reached the floor |
| scale | fn-nest build | 4.00x | ≤ 13.42x | PASS | use_facts 1536 → 6144 (4.00x, limit 13.42x) |
| scale | module-path-nest check | 5.18x | ≤ 14.36x | PASS | hashes 26740 → 138452 (5.18x, limit 14.36x) |
| scale | module-path-nest fmt | 10.02x | ≤ 28.72x | PASS | alloc_bytes 162121 → 1623810 (10.02x, limit 28.72x) |
| scale | module-path-nest build | 7.23x | ≤ 14.36x | PASS | hashes 1923 → 13899 (7.23x, limit 14.36x) |
| scale | coverage: node kinds | 122/122 | 122/122 | PASS | exempt: Error |
| scale | coverage: node kinds repeated | 113/122 | reported | PASS | in no repeat shape: ReturnStmt, RangeExpr, LogicalOrExpr, LogicalAndExpr, BitwiseOrExpr, BitwiseXorExpr, BitwiseAndExpr, ShiftExpr, WhileExpr; exempt: Error |
| scale | coverage: node kinds nested | 59/122 | reported | PASS | in no nest shape: EnumDecl, TraitDecl, ImplDecl, TypeDecl, TestsBlock, Decorator, DefaultValue, ConstParameter, LifetimeParameter, BoundList, WhereClause, WhereBound, TypeDefault, ConstArgument, AssociatedTypeBinding, NamedArgument, EmbeddedField, EnumVariant, VariantSharedData, AssociatedTypeDecl, Derivation, DiscardStmt, BreakStmt, ContinueStmt, UsingStmt, ElseIfClause, MatchGuard, PipeExpr, RefExpr, DerefExpr, PowerExpr, TryExpr, SuspendExpr, PathExpr, TypeArgsExpr, TrailingCallExpr, PlaceholderExpr, MapExpr, MapEntry, SpreadExpr, ComprehensionExpr, ComprehensionFor, ComprehensionIf, ContextExpr, ContextEntry, Interpolation, LiteralPattern, NamedPattern, DataPattern, DataPatternField, SpreadPattern, RangePattern, DynType, ImplType, RefType, UnionType, ParenType, FunctionType, ProjectionType, ContextType, RestType, InferType, MarkerBound; exempt: Error |
| recheck-precision | modules rechecked, private body edit | 1 | ≤ 1 | PASS |  |
| recheck-precision | modules rechecked, public signature edit | 4 | ≤ 3 | FAIL | m004 and its dependents |
| errors-per-run | semantic: 10 mistakes reported once | 10 of 10 | all, once | PASS | 0 reported twice or more; 0 on other lines |
| errors-per-run | mixed: 10 mistakes reported once | 10 of 10 | all, once | PASS | 0 reported twice or more; 0 on other lines |
| diag-location | diagnostics on the mistake's line | 98.5% | ≥ 95.0% | PASS | 67 of 68; misses: operator-line-break@9 |
| fixit-safety | fix-its that add no error | 100.0% | ≥ 100.0% | PASS | 36 of 36 safe |
| fmt | hd fmt, 10k lines | 30 ms | ≤ 200 ms | PASS |  |
| fmt | second hd fmt changes nothing | no change | idempotent | PASS |  |
| check-cost | checked run time / unchecked run time | 1.91x | ≤ 1.30x | FAIL | checked 333 ms, unchecked 174 ms |
| dev-speed | geomean dev / optimized | 1.48x | ≤ 4.00x | PASS | fib 0.96x, sum 1.32x, string-build 1.75x, map 1.20x, sort 2.73x |
| dev-speed | worst case dev / optimized | 2.73x | ≤ 10.00x | PASS | sort |

## Pillar 2

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| resources | warm check, 10k lines: CPU time | 0.0 ms | ≤ 200 ms | PASS |  |
| resources | warm check, 10k lines: peak RSS | 25.5 MB | ≤ 50.0 MB | PASS |  |
| resources | check, small, cold | 0.13 CPU-s, 79.5 MB | completes ≤ 30 s | PASS | wall 106 ms |
| resources | check, small, warm | 0.00 CPU-s, 25.5 MB | completes ≤ 30 s | PASS | wall 6.9 ms |
| resources | test, small, cold | 0.91 CPU-s, 167.6 MB | completes ≤ 30 s | PASS | wall 502 ms |
| resources | test, small, warm | 0.01 CPU-s, 49.0 MB | completes ≤ 30 s | PASS | wall 24 ms |
| resources | build, small, cold | 0.74 CPU-s, 151.0 MB | completes ≤ 30 s | PASS | wall 391 ms |
| resources | build, small, warm | 0.00 CPU-s, 25.6 MB | completes ≤ 30 s | PASS | wall 8.3 ms |
| resources | check, 10k, cold | 0.30 CPU-s, 112.1 MB | completes ≤ 30 s | PASS | wall 198 ms |
| resources | check, 10k, warm | 0.00 CPU-s, 25.5 MB | completes ≤ 30 s | PASS | wall 10 ms |
| resources | test, 10k, cold | 1.36 CPU-s, 213.4 MB | completes ≤ 30 s | PASS | wall 801 ms |
| resources | test, 10k, warm | 0.05 CPU-s, 65.6 MB | completes ≤ 30 s | PASS | wall 43 ms |
| resources | build, 10k, cold | 0.74 CPU-s, 152.9 MB | completes ≤ 30 s | PASS | wall 396 ms |
| resources | build, 10k, warm | 0.00 CPU-s, 25.6 MB | completes ≤ 30 s | PASS | wall 9.1 ms |
| resources | check, 50k, cold | 1.07 CPU-s, 259.6 MB | completes ≤ 150 s | PASS | wall 611 ms |
| resources | check, 50k, warm | 0.00 CPU-s, 31.6 MB | completes ≤ 150 s | PASS | wall 12 ms |
| resources | test, 50k, cold | 3.41 CPU-s, 444.7 MB | completes ≤ 150 s | PASS | wall 2148 ms |
| resources | test, 50k, warm | 0.20 CPU-s, 130.6 MB | completes ≤ 150 s | PASS | wall 130 ms |
| resources | build, 50k, cold | 0.85 CPU-s, 158.7 MB | completes ≤ 150 s | PASS | wall 451 ms |
| resources | build, 50k, warm | 0.00 CPU-s, 29.7 MB | completes ≤ 150 s | PASS | wall 12 ms |
| long-session | RSS growth, REPL inputs 100 to 1000 | 692.8 MB | ≤ 22.0 MB | FAIL | RSS 127.7 MB at input 100, 820.5 MB at input 1000; build per input 97 ms at 50, 1129 ms at 1000; 4 KiB pages |
| startup | hd --version: wall time | 4.3 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: peak RSS | 9.6 MB | ≤ 10.0 MB | PASS |  |
| startup | hd check empty.hd, just written: wall time | 6.2 ms | ≤ 20 ms | PASS | Timing change ≤10%: noise. |
| startup | hd check empty.hd, just written: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: peak RSS | 16.8 MB | ≤ 10.0 MB | FAIL |  |
| startup | hd check empty.hd, settled: wall time | 5.6 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: peak RSS | 16.5 MB | ≤ 10.0 MB | FAIL |  |
| concurrency | p95 latency at N = 4 vs N = 1 | 1.80x | ≤ 1.50x | FAIL | p95 113 ms at N = 1; 4 cores; total CPU 340 ms |
| concurrency | p95 latency at N = 16 vs N = 1 | 3.72x | ≤ 6.00x | PASS | p95 113 ms at N = 1; 4 cores; total CPU 740 ms |
| concurrency | total CPU growth exponent, N = 1 to 16 | 0.66 | &lt; 1.00 (sublinear) | PASS | 120 ms at N = 1, 740 ms at N = 16 |
| disk | artifacts per worktree | 0.0 MB | ≤ 10.0 MB | PASS | 10 files; HD_CACHE 16.6 MB, shared per user, not counted |
| disk | toolchain, once per machine | 35.4 MB | recorded, no target | PASS | toolchain files: /home/runner/work/hd-lang/hd-lang/target/dist/hd |
| parallel-speedup | speedup, 50k lines, 4 threads vs 1 | 2.05x | ≥ 2.40x | FAIL | by --jobs |
| cache-contention | dependency cache, 8 concurrent fetches: no corruption | intact | no corruption | PASS |  |
| cache-contention | dependency cache, 8 concurrent fetches: fetched once | 16 | ≤ 2, one check's connections | FAIL | connections to the remote |
| cache-contention | compilation cache, 8 concurrent checks: no corruption | intact | no corruption | PASS |  |
| cache-contention | compilation cache, 8 concurrent checks: written once | 361 files | the files of one check's cache | FAIL | one check alone: 36 files |
| cache-growth | cache size after 100 edits, cap 5 MB | 13.5 MB | ≤ 5.0 MB | FAIL | cap set by HD_CACHE_MAX_SIZE |
| io-per-check | source files read, warm check after one edit | 1 | ≤ 1 | PASS | 80 stat'ed; 79 source files; edited src/m039.hd |
| fetch-dedup | connections to the remote, 4 worktrees | 2 | = the first worktree's | PASS | the first worktree's: 2 |

## Pillar 3

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| proptest-perf | property cases per second | 98k/s | ≥ 100k/s | FAIL | 6000 extra cases took 61 ms; hd test, median of 3 |
| proptest-perf | time to shrink a known failure | 1.4 ms | ≤ 1000 ms | PASS | shrink=500 minus shrink=0, median of 3 |
| unit-test-perf | 1,000 unit tests, warm | 52 ms | ≤ 1000 ms | PASS | the run reports 1000 of 1000 passed Timing change ≤10%: noise. |
| unit-test-perf | overhead per unit test | 0.0 ms | ≤ 1.0 ms | PASS | 100 tests: 20 ms |
| integration-test-perf | setup per integration test program | 5.9 ms | ≤ 20 ms | PASS | 10 programs: 76 ms for 21 tests, 3.6 ms per test Timing change ≤10%: noise. |
| integration-test-perf | total time growth in programs | 0.879 | exponent &lt; 1 (sublinear) | PASS | beyond the 0-program run: 16 ms at 2, 64 ms at 10 programs |
| integration-test-perf | cost per doc test | 4.2 ms | ≤ 20 ms | PASS | 10 doc tests: 56 ms; the run reports 11 of 11 passed Timing change ≤10%: noise. |
| runtime | geomean hd / Node | 0.44x | ≤ 1.50x | PASS | 5 cases |
| runtime | fib: hd / Node | 0.75x | ≤ 3.00x | PASS | hd 6.1 ms (p10 6.1, p90 6.2), Node 8.1 ms, Python 77 ms; release build, run as hd run |
| runtime | sum: hd / Node | 0.13x | ≤ 3.00x | PASS | hd 5.5 ms (p10 5.4, p90 5.5), Node 43 ms, Python 234 ms; release build, run as hd run |
| runtime | string-build: hd / Node | 0.55x | ≤ 3.00x | PASS | hd 2.7 ms (p10 2.7, p90 2.8), Node 4.9 ms, Python 12 ms; release build, run as hd run |
| runtime | map: hd / Node | 0.69x | ≤ 3.00x | PASS | hd 4.1 ms (p10 4.0, p90 4.1), Node 5.9 ms, Python 15 ms; release build, run as hd run |
| runtime | sort: hd / Node | 0.44x | ≤ 3.00x | PASS | hd 8.1 ms (p10 8.0, p90 8.4), Node 18 ms, Python 15 ms; release build, run as hd run |
| allocations | counted loop, bytes per iteration | - | 0 allocations (&lt; 1 B/iter) | N/A | not supported by this hd: the program does not run on Node, so V8 heap statistics are out of reach, and no other allocation counter is known |
| allocations | list loop, bytes per iteration | - | 0 allocations (&lt; 1 B/iter) | N/A | not supported by this hd: the program does not run on Node, so V8 heap statistics are out of reach, and no other allocation counter is known |
| allocations | map loop, bytes per iteration | - | 0 allocations (&lt; 1 B/iter) | N/A | not supported by this hd: the program does not run on Node, so V8 heap statistics are out of reach, and no other allocation counter is known |
| allocations | iterator chain, bytes per iteration | - | ≤ 1 allocation (≤ 32 B/iter) | N/A | not supported by this hd: the program does not run on Node, so V8 heap statistics are out of reach, and no other allocation counter is known |
| size-startup-heap | tiny program, release Wasm size | - | ≤ 2048 B | N/A | not supported by this hd: the build wrote no .wasm file (release build, run as hd run) |
| size-startup-heap | tiny program, start to first output | 5.9 ms | ≤ 5.0 ms | FAIL | release build, run as hd run |
| size-startup-heap | peak heap, map: hd / Node | 0.50x | ≤ 2.00x | PASS | hd +6.9 MB, Node +13.9 MB over an empty program |
| size-startup-heap | peak heap, string-build: hd / Node | 0.15x | ≤ 2.00x | PASS | hd +3.0 MB, Node +19.8 MB over an empty program |
| host-call-overhead | Console println, per call | 2.5 µs | ≤ 1.0 µs | FAIL | 100000 calls; release build, run as hd run Timing change ≤10%: noise. |
| host-call-overhead | Fs read_text!, per call | 8.7 µs | ≤ 10 µs | PASS | 10000 calls; release build, run as hd run Timing change ≤10%: noise. |
| host-call-overhead | serde boundary (list_dir!), per call | 16 µs | ≤ 5.0 µs | FAIL | 10000 calls; release build, run as hd run |
| suspension-overhead | await of a ready value, per await | 0.92 ns | ≤ 100 ns | PASS | 0.92 ns per iteration; release build, run as hd run |
| suspension-overhead | all! of two ready tasks, throughput | 11.6M/s | ≥ 1.0M/s | PASS | 173 ns per iteration; release build, run as hd run |
| suspension-overhead | race! of two ready tasks, throughput | 9.9M/s | ≥ 1.0M/s | PASS | 203 ns per iteration; release build, run as hd run |
| serde-throughput | JSON encode, hd / Node MB/s | 0.13x | ≥ 0.50x | FAIL | hd 79 MB/s (45488 B document), Node 611 MB/s; release build, run as hd run |
| serde-throughput | JSON decode, hd / Node MB/s | 0.16x | ≥ 0.50x | FAIL | hd 37 MB/s (45488 B document), Node 232 MB/s; release build, run as hd run |
| text-throughput | string build, hd / Node MB/s | 2.26x | ≥ 0.50x | PASS | hd 366 MB/s, Node 162 MB/s; 100000 words, 1088890 bytes per text; hd StringBuilder, Node Array.join; release build, run as hd run |
| text-throughput | split, hd / Node MB/s | 0.82x | ≥ 0.50x | PASS | hd 398 MB/s, Node 483 MB/s; 100000 words, 1088890 bytes per text; release build, run as hd run |
| text-throughput | regex find_all, hd / Node MB/s | 0.52x | ≥ 0.50x | PASS | hd 62 MB/s, Node 119 MB/s; 100000 words, 1088890 bytes per text; release build, run as hd run |
| dead-code | Wasm bytes per 1,000 lines | - | ≤ 10240 B | FAIL | the build wrote no file to measure (release build, run as hd run) |
| dead-code | no unused std in the program | - | none | FAIL | the build wrote no file to measure (release build, run as hd run) |
| long-run-memory | RSS growth after warm-up, 1 min | 0.0 MB | ≤ 10.0 MB | PASS | 17322000 requests; RSS 36.3 MB after warm-up, 36.3 MB at the end; release build, run as hd run |

## Correctness gate

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| conformance | pass rate, known failures excluded | 100.0% | ≥ 100.0% | PASS | 9933 of 9933 unlisted cases passed |
| conformance | listed known failures | 0 | ≤ 0 | PASS | KNOWN_FAILURES.tsv |
| incremental-soundness | incremental equals clean, after each edit | 100.0% | ≥ 100.0% | PASS | 20 of 20 runs matched over 16 edits |

## Recent runs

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
