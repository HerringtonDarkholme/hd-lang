# Daily goal metrics

Finished: 2026-12-07T05:34:48.936Z. Commit: 80cf3cb5dbf061b527efed760b16120af929131a.
Machine: ubuntu-latest, 4 CPUs (Intel(R) Xeon(R) Platinum 8370C CPU @ 2.80GHz).
Compiler: target/dist/hd.

299 passed, 19 failed, 0 n/a.

Timing movements of 10% or less are flagged as noise, not regressions.

## Changed since the previous run

- edit-latency: p50 check after an edit: pass 25 ms → pass 41 ms
- edit-latency: p95 check after an edit: pass 27 ms → pass 44 ms
- cold-check: median cold check, 10k lines: pass 139 ms → pass 226 ms
- test-latency: median edit-then-test: pass 71 ms → pass 119 ms
- pathological: overlapping-from: time at 4x: pass 85 ms → pass 161 ms
- pathological: deep-blocks: time at 4x: pass 76 ms → pass 129 ms
- pathological: deep-parens: time at 4x: pass 72 ms → pass 136 ms
- pathological: method-chain: time at 4x: pass 73 ms → pass 123 ms
- pathological: iterator-chain: time at 4x: pass 78 ms → pass 125 ms
- pathological: wide-list-literal: time at 4x: pass 84 ms → pass 155 ms
- pathological: large-enum-match: time at 4x: pass 74 ms → pass 130 ms
- pathological: deep-generic: time at 4x: pass 84 ms → pass 129 ms
- pathological: question-chain: time at 4x: pass 76 ms → pass 138 ms
- pathological: big-file: time at 4x: pass 131 ms → pass 224 ms
- fmt: hd fmt, 10k lines: pass 18 ms → pass 33 ms
- dev-speed: geomean dev / optimized: pass 1.56x → pass 1.80x
- dev-speed: worst case dev / optimized: pass 3.70x → pass 3.17x
- startup: hd --version: wall time: pass 2.0 ms → pass 3.0 ms
- startup: hd check empty.hd, just written: wall time: pass 4.0 ms → pass 5.0 ms
- startup: hd check empty.hd, settled: wall time: pass 3.0 ms → pass 5.0 ms
- concurrency: p95 latency at N = 4 vs N = 1: fail 1.61x → pass 1.47x
- proptest-perf: property cases per second: pass 140k/s → fail 85k/s
- proptest-perf: time to shrink a known failure: pass 2.0 ms → pass 7.0 ms
- unit-test-perf: 1,000 unit tests, warm: pass 40 ms → pass 59 ms
- integration-test-perf: setup per integration test program: pass 0.9 ms → pass 1.1 ms
- integration-test-perf: total time growth in programs: pass 0.629 → pass 0.399
- integration-test-perf: cost per doc test: pass 3.1 ms → pass 5.4 ms
- runtime: sum: hd / Node: pass 0.13x → pass 0.10x
- runtime: string-build: hd / Node: pass 0.58x → pass 0.47x
- runtime: map: hd / Node: pass 0.61x → pass 0.68x
- allocations: list loop, bytes per iteration: pass 0.00 B/iter → pass 0.05 B/iter
- allocations: iterator chain, bytes per iteration: pass 0.00 B/iter → pass 0.06 B/iter
- size-startup-heap: tiny program, start to first output: pass 2.0 ms → pass 4.0 ms
- host-call-overhead: Fs read_text!, per call: pass 7.2 µs → pass 4.8 µs
- host-call-overhead: serde boundary (list_dir!), per call: fail 14 µs → fail 9.9 µs
- suspension-overhead: all! of two ready tasks, throughput: pass 14.3M/s → pass 9.5M/s
- suspension-overhead: race! of two ready tasks, throughput: pass 11.4M/s → pass 6.0M/s
- serde-throughput: JSON encode, hd / Node MB/s: fail 0.19x → fail 0.16x
- text-throughput: string build, hd / Node MB/s: pass 1.78x → pass 2.07x
- text-throughput: split, hd / Node MB/s: pass 1.12x → pass 1.28x

## Pillar 1

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| edit-latency | p50 check after an edit | 41 ms | ≤ 50 ms | PASS |  |
| edit-latency | p95 check after an edit | 44 ms | ≤ 200 ms | PASS |  |
| cold-check | median cold check, 10k lines | 226 ms | ≤ 1000 ms | PASS |  |
| test-latency | median edit-then-test | 119 ms | ≤ 300 ms | PASS |  |
| mistakes | programs with exactly one diagnostic | 100.0% | ≥ 95.0% | PASS | 68 of 68 |
| mistakes | one diagnostic with the expected code | 100.0% | ≥ 95.0% | PASS | 68 of 68 |
| mistakes | fix-it makes hd check pass | 54.4% | ≥ 80.0% | FAIL | 37 of 68 resolved; 37 offered a fix-it |
| mistakes | largest diagnostic text (bytes / 4) | 74 tokens | ≤ 60 tokens | FAIL | largest: interpolate-optional; median 35 tokens, 139 B; 63 of 68 within |
| mistakes | largest diagnostic JSON (bytes / 4) | 197 tokens | ≤ 60 tokens | FAIL | largest: interpolate-optional, 787 B; median 76 tokens, 303 B; 68 diagnostics |
| answer-size | hd doc of a data type | 153 B | ≤ 1000 B | PASS |  |
| answer-size | one failing hd test, text | 319 B | ≤ 800 B | PASS |  |
| answer-size | one failing test, JSON object | 139 B | ≤ 400 B | PASS |  |
| answer-size | one diagnostic, JSON object | 159 B | ≤ 600 B | PASS |  |
| determinism | inputs with byte-identical output | 8 of 8 | all identical | PASS |  |
| pathological | overlapping-from: time at 4x | 161 ms | ≤ 2000 ms | PASS |  |
| pathological | overlapping-from: peak RSS at 4x | 87.6 MB | ≤ 200.0 MB | PASS |  |
| pathological | overlapping-from: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 135.0 → 161.0 ms, start-up 129.0 ms |
| pathological | deep-blocks: time at 4x | 129 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-blocks: peak RSS at 4x | 84.8 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-blocks: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 125.0 → 129.0 ms, start-up 129.0 ms |
| pathological | deep-parens: time at 4x | 136 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-parens: peak RSS at 4x | 84.6 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-parens: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 122.0 → 136.0 ms, start-up 129.0 ms |
| pathological | method-chain: time at 4x | 123 ms | ≤ 2000 ms | PASS |  |
| pathological | method-chain: peak RSS at 4x | 91.0 MB | ≤ 200.0 MB | PASS |  |
| pathological | method-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 139.0 → 123.0 ms, start-up 129.0 ms |
| pathological | iterator-chain: time at 4x | 125 ms | ≤ 2000 ms | PASS |  |
| pathological | iterator-chain: peak RSS at 4x | 86.8 MB | ≤ 200.0 MB | PASS |  |
| pathological | iterator-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 129.0 → 125.0 ms, start-up 129.0 ms |
| pathological | wide-list-literal: time at 4x | 155 ms | ≤ 2000 ms | PASS |  |
| pathological | wide-list-literal: peak RSS at 4x | 91.6 MB | ≤ 200.0 MB | PASS |  |
| pathological | wide-list-literal: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 127.0 → 155.0 ms, start-up 129.0 ms |
| pathological | large-enum-match: time at 4x | 130 ms | ≤ 2000 ms | PASS |  |
| pathological | large-enum-match: peak RSS at 4x | 88.4 MB | ≤ 200.0 MB | PASS |  |
| pathological | large-enum-match: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 134.0 → 130.0 ms, start-up 129.0 ms |
| pathological | deep-generic: time at 4x | 129 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-generic: peak RSS at 4x | 84.6 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-generic: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 131.0 → 129.0 ms, start-up 129.0 ms |
| pathological | question-chain: time at 4x | 138 ms | ≤ 2000 ms | PASS |  |
| pathological | question-chain: peak RSS at 4x | 91.7 MB | ≤ 200.0 MB | PASS |  |
| pathological | question-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 132.0 → 138.0 ms, start-up 129.0 ms |
| pathological | big-file: time at 4x | 224 ms | ≤ 2000 ms | PASS |  |
| pathological | big-file: peak RSS at 4x | 128.7 MB | ≤ 200.0 MB | PASS |  |
| pathological | big-file: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 168.0 → 224.0 ms, start-up 129.0 ms |
| scale | fn-items check | 4.10x | ≤ 5x | PASS | hashes 165707 → 679459 (4.10x, limit 5.00x) |
| scale | fn-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 24500 → 98000 (4.00x, limit 5.00x) |
| scale | fn-items build | 4.04x | ≤ 5x | PASS | hashes 524993 → 2121760 (4.04x, limit 5.00x) |
| scale | bang-chain check | 4.10x | ≤ 5x | PASS | hashes 160284 → 656857 (4.10x, limit 5.00x) |
| scale | bang-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 20500 → 82000 (4.00x, limit 5.00x) |
| scale | bang-chain build | 4.05x | ≤ 5x | PASS | hashes 492628 → 1993174 (4.05x, limit 5.00x) |
| scale | struct-items check | 4.12x | ≤ 5x | PASS | hashes 165612 → 682765 (4.12x, limit 5.00x) |
| scale | struct-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 48000 → 192000 (4.00x, limit 5.00x) |
| scale | struct-items build | 4.03x | ≤ 5x | PASS | hashes 689698 → 2776079 (4.03x, limit 5.00x) |
| scale | enum-items check | 4.08x | ≤ 5x | PASS | hashes 444836 → 1815445 (4.08x, limit 5.00x) |
| scale | enum-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 94000 → 376000 (4.00x, limit 5.00x) |
| scale | enum-items build | 4.03x | ≤ 5x | PASS | hashes 1449105 → 5836332 (4.03x, limit 5.00x) |
| scale | trait-items check | 4.05x | ≤ 5x | PASS | hashes 829434 → 3356767 (4.05x, limit 5.00x) |
| scale | trait-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 90000 → 360000 (4.00x, limit 5.00x) |
| scale | trait-items build | 4.03x | ≤ 5x | PASS | hashes 1796226 → 7239283 (4.03x, limit 5.00x) |
| scale | impl-methods check | 4.14x | ≤ 5x | PASS | hashes 235037 → 974180 (4.14x, limit 5.00x) |
| scale | impl-methods fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 34000 → 136000 (4.00x, limit 5.00x) |
| scale | impl-methods build | 4.05x | ≤ 5x | PASS | hashes 762106 → 3089949 (4.05x, limit 5.00x) |
| scale | traits-of-one-struct check | 4.09x | ≤ 5x | PASS | hashes 593872 → 2429835 (4.09x, limit 5.00x) |
| scale | traits-of-one-struct fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 58500 → 234000 (4.00x, limit 5.00x) |
| scale | traits-of-one-struct build | 4.05x | ≤ 5x | PASS | hashes 1180838 → 4782577 (4.05x, limit 5.00x) |
| scale | impls-of-one-trait check | 4.08x | ≤ 5x | PASS | hashes 527114 → 2149827 (4.08x, limit 5.00x) |
| scale | impls-of-one-trait fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 58500 → 234000 (4.00x, limit 5.00x) |
| scale | impls-of-one-trait build | 4.04x | ≤ 5x | PASS | hashes 1498399 → 6048296 (4.04x, limit 5.00x) |
| scale | operator-impls check | 4.05x | ≤ 5x | PASS | hashes 653081 → 2645518 (4.05x, limit 5.00x) |
| scale | operator-impls fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 92000 → 368000 (4.00x, limit 5.00x) |
| scale | operator-impls build | 4.02x | ≤ 5x | PASS | hashes 1545333 → 6219108 (4.02x, limit 5.00x) |
| scale | derive-items check | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | derive-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 82000 → 328000 (4.00x, limit 5.00x) |
| scale | derive-items build | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | dyn-values check | 4.05x | ≤ 5x | PASS | hashes 714905 → 2897229 (4.05x, limit 5.00x) |
| scale | dyn-values fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 62000 → 248000 (4.00x, limit 5.00x) |
| scale | dyn-values build | 4.02x | ≤ 5x | PASS | hashes 2273114 → 9145464 (4.02x, limit 5.00x) |
| scale | consts check | 4.16x | ≤ 5x | PASS | hashes 44130 → 183751 (4.16x, limit 5.00x) |
| scale | consts fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | consts build | 4.02x | ≤ 5x | PASS | hashes 278645 → 1120449 (4.02x, limit 5.00x) |
| scale | local-items check | 4.06x | ≤ 5x | PASS | hashes 496984 → 2019073 (4.06x, limit 5.00x) |
| scale | local-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 79500 → 318000 (4.00x, limit 5.00x) |
| scale | local-items build | 4.03x | ≤ 5x | PASS | hashes 1381212 → 5560542 (4.03x, limit 5.00x) |
| scale | syntax-items check | 4.00x | ≤ 5x | PASS | item_body_checks 1700 → 6800 (4.00x, limit 5.00x) |
| scale | syntax-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 319800 → 1279200 (4.00x, limit 5.00x) |
| scale | syntax-items build | 4.00x | ≤ 5x | PASS | item_body_checks 1700 → 6800 (4.00x, limit 5.00x) |
| scale | struct-chain check | 4.15x | ≤ 5x | PASS | hashes 123805 → 513718 (4.15x, limit 5.00x) |
| scale | struct-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 21000 → 84000 (4.00x, limit 5.00x) |
| scale | struct-chain-values check | 4.08x | ≤ 5x | PASS | hashes 98211 → 400460 (4.08x, limit 5.00x) |
| scale | struct-chain-values fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | struct-chain-values build | 4.00x | ≤ 5x | PASS | scope_probes 4900 → 19600 (4.00x, limit 5.00x) |
| scale | modules check | 4.02x | ≤ 5x | PASS | hashes 810670 → 3262045 (4.02x, limit 5.00x) |
| scale | modules fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 36000 → 144000 (4.00x, limit 5.00x) |
| scale | modules build | 4.02x | ≤ 5x | PASS | hashes 1177445 → 4738540 (4.02x, limit 5.00x) |
| scale | use-names check | 4.09x | ≤ 5x | PASS | hashes 171067 → 699610 (4.09x, limit 5.00x) |
| scale | use-names fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 36000 → 144000 (4.00x, limit 5.00x) |
| scale | use-names build | 4.04x | ≤ 5x | PASS | hashes 531215 → 2143531 (4.04x, limit 5.00x) |
| scale | generic-fns check | 4.03x | ≤ 5x | PASS | hashes 269041 → 1084307 (4.03x, limit 5.00x) |
| scale | generic-fns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 41500 → 166000 (4.00x, limit 5.00x) |
| scale | generic-fns build | 4.02x | ≤ 5x | PASS | hashes 939703 → 3775730 (4.02x, limit 5.00x) |
| scale | generic-params check | 4.26x | ≤ 5x | PASS | hashes 15514 → 66159 (4.26x, limit 5.00x) |
| scale | generic-params fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 2500 → 10000 (4.00x, limit 5.00x) |
| scale | generic-params build | 4.15x | ≤ 5x | PASS | hashes 24180 → 100339 (4.15x, limit 5.00x) |
| scale | param-bounds check | 4.15x | ≤ 5x | PASS | hashes 46285 → 192275 (4.15x, limit 5.00x) |
| scale | param-bounds fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 7100 → 28400 (4.00x, limit 5.00x) |
| scale | param-bounds build | 4.13x | ≤ 5x | PASS | hashes 57353 → 236868 (4.13x, limit 5.00x) |
| scale | type-defaults check | 4.02x | ≤ 5x | PASS | hashes 1019115 → 4094647 (4.02x, limit 5.00x) |
| scale | type-defaults fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 118000 → 472000 (4.00x, limit 5.00x) |
| scale | type-defaults build | 4.02x | ≤ 5x | PASS | hashes 2117236 → 8515980 (4.02x, limit 5.00x) |
| scale | alias-chain check | 4.00x | ≤ 5x | PASS | scope_probes 6000 → 24000 (4.00x, limit 5.00x) |
| scale | alias-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 9200 → 36800 (4.00x, limit 5.00x) |
| scale | alias-chain build | 4.00x | ≤ 5x | PASS | scope_probes 6000 → 24000 (4.00x, limit 5.00x) |
| scale | row-chain check | 4.09x | ≤ 5x | PASS | hashes 191459 → 782293 (4.09x, limit 5.00x) |
| scale | row-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 35000 → 140000 (4.00x, limit 5.00x) |
| scale | row-chain build | 4.04x | ≤ 5x | PASS | hashes 580078 → 2342100 (4.04x, limit 5.00x) |
| scale | row-traits check | 4.00x | ≤ 5x | PASS | scope_probes 2200 → 8800 (4.00x, limit 5.00x) |
| scale | row-traits fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 7400 → 29600 (4.00x, limit 5.00x) |
| scale | row-traits build | 4.00x | ≤ 5x | PASS | scope_probes 2200 → 8800 (4.00x, limit 5.00x) |
| scale | closures check | 4.00x | ≤ 5x | PASS | hashes 157181 → 629266 (4.00x, limit 5.00x) |
| scale | closures fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 28000 → 112000 (4.00x, limit 5.00x) |
| scale | closures build | 4.00x | ≤ 5x | PASS | hashes 897884 → 3591537 (4.00x, limit 5.00x) |
| scale | generic-local-fns check | 4.09x | ≤ 5x | PASS | hashes 213344 → 872458 (4.09x, limit 5.00x) |
| scale | generic-local-fns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 42000 → 168000 (4.00x, limit 5.00x) |
| scale | generic-local-fns build | 4.02x | ≤ 5x | PASS | hashes 1117186 → 4493288 (4.02x, limit 5.00x) |
| scale | let-statements check | 4.13x | ≤ 5x | PASS | hashes 32519 → 134444 (4.13x, limit 5.00x) |
| scale | let-statements fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 20000 → 80000 (4.00x, limit 5.00x) |
| scale | let-statements build | 4.11x | ≤ 5x | PASS | hashes 280043 → 1149802 (4.11x, limit 5.00x) |
| scale | matches check | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | matches fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 47000 → 188000 (4.00x, limit 5.00x) |
| scale | matches build | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | enum-arms check | 4.25x | ≤ 5x | PASS | hashes 50998 → 216633 (4.25x, limit 5.00x) |
| scale | enum-arms fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 22500 → 90000 (4.00x, limit 5.00x) |
| scale | enum-arms build | 4.05x | ≤ 5x | PASS | hashes 217179 → 879728 (4.05x, limit 5.00x) |
| scale | tuple-patterns check | 4.02x | ≤ 5x | PASS | hashes 89396 → 359728 (4.02x, limit 5.00x) |
| scale | tuple-patterns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 27500 → 110000 (4.00x, limit 5.00x) |
| scale | tuple-patterns build | 4.01x | ≤ 5x | PASS | hashes 447074 → 1791055 (4.01x, limit 5.00x) |
| scale | range-patterns check | 4.08x | ≤ 5x | PASS | hashes 224712 → 917173 (4.08x, limit 5.00x) |
| scale | range-patterns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 59000 → 236000 (4.00x, limit 5.00x) |
| scale | range-patterns build | 4.03x | ≤ 5x | PASS | hashes 910168 → 3663561 (4.03x, limit 5.00x) |
| scale | wide-struct check | 4.16x | ≤ 5x | PASS | hashes 39112 → 162712 (4.16x, limit 5.00x) |
| scale | wide-struct fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 27000 → 108000 (4.00x, limit 5.00x) |
| scale | wide-struct build | 4.01x | ≤ 5x | PASS | hashes 259736 → 1042838 (4.01x, limit 5.00x) |
| scale | call-args check | 4.07x | ≤ 5x | PASS | hashes 4156 → 16905 (4.07x, limit 5.00x) |
| scale | call-args fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 2400 → 9600 (4.00x, limit 5.00x) |
| scale | call-args build | 4.04x | ≤ 5x | PASS | hashes 23039 → 93006 (4.04x, limit 5.00x) |
| scale | binary-chain check | 4.00x | ≤ 5x | PASS | lexed_bytes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | binary-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | binary-chain build | 4.04x | ≤ 5x | PASS | hashes 35980 → 145186 (4.04x, limit 5.00x) |
| scale | interpolation check | 4.00x | ≤ 5x | PASS | lexed_bytes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | interpolation fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | interpolation build | 4.03x | ≤ 5x | PASS | hashes 4431310 → 17877780 (4.03x, limit 5.00x) |
| scale | list-literal check | 4.00x | ≤ 5x | PASS | join_work 500 → 2000 (4.00x, limit 5.00x) |
| scale | list-literal fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 6000 → 24000 (4.00x, limit 5.00x) |
| scale | list-literal build | 4.11x | ≤ 5x | PASS | hashes 59031 → 242646 (4.11x, limit 5.00x) |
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
| scale | option-nest check | 4.19x | ≤ 5x | PASS | hashes 1724 → 7230 (4.19x, limit 5.00x) |
| scale | option-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | option-nest build | 4.10x | ≤ 5x | PASS | hashes 12689 → 52017 (4.10x, limit 5.00x) |
| scale | list-type-nest check | 4.21x | ≤ 5x | PASS | hashes 1182 → 4980 (4.21x, limit 5.00x) |
| scale | list-type-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | list-type-nest build | 4.03x | ≤ 5x | PASS | hashes 5777 → 23267 (4.03x, limit 5.00x) |
| scale | generic-nest check | 4.31x | ≤ 5x | PASS | hashes 1589 → 6841 (4.31x, limit 5.00x) |
| scale | generic-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-nest build | 4.55x | ≤ 5x | PASS | hashes 6623 → 30128 (4.55x, limit 5.00x) |
| scale | paren-nest check | 3.67x | ≤ 5x | PASS | allocs 328 → 1203 (3.67x, limit 5.00x) |
| scale | paren-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | paren-nest build | 3.80x | ≤ 5x | PASS | allocs 881 → 3345 (3.80x, limit 5.00x) |
| scale | arith-nest check | 4.01x | ≤ 5x | PASS | hashes 419 → 1679 (4.01x, limit 5.00x) |
| scale | arith-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | arith-nest build | 4.17x | ≤ 5x | PASS | hashes 7477 → 31216 (4.17x, limit 5.00x) |
| scale | bool-nest check | 3.96x | ≤ 5x | PASS | hashes 377 → 1492 (3.96x, limit 5.00x) |
| scale | bool-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | bool-nest build | 4.08x | ≤ 5x | PASS | use_facts 997 → 4069 (4.08x, limit 5.00x) |
| scale | bit-nest check | 4.00x | ≤ 5x | PASS | lexed_bytes 512 → 2048 (4.00x, limit 5.00x) |
| scale | bit-nest fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 512 → 2048 (4.00x, limit 5.00x) |
| scale | bit-nest build | 4.25x | ≤ 5x | PASS | hashes 10890 → 46241 (4.25x, limit 5.00x) |
| scale | tuple-nest check | 4.07x | ≤ 5x | PASS | hashes 1911 → 7778 (4.07x, limit 5.00x) |
| scale | tuple-nest fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 336 → 1344 (4.00x, limit 5.00x) |
| scale | tuple-nest build | 4.01x | ≤ 5x | PASS | hashes 12728 → 51050 (4.01x, limit 5.00x) |
| scale | tuple-nest-string check | 4.04x | ≤ 5x | PASS | hashes 1932 → 7801 (4.04x, limit 5.00x) |
| scale | tuple-nest-string fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 384 → 1536 (4.00x, limit 5.00x) |
| scale | tuple-nest-string build | 4.31x | ≤ 5x | PASS | control 406 → 1750 (4.31x, limit 5.00x) |
| scale | if-expr-nest check | 3.74x | ≤ 5x | PASS | hashes 319 → 1193 (3.74x, limit 5.00x) |
| scale | if-expr-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | if-expr-nest build | 3.84x | ≤ 5x | PASS | use_facts 728 → 2792 (3.84x, limit 5.00x) |
| scale | call-nest check | 3.81x | ≤ 5x | PASS | hashes 531 → 2021 (3.81x, limit 5.00x) |
| scale | call-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | call-nest build | 2.93x | ≤ 5x | PASS | use_facts 349 → 1021 (2.93x, limit 5.00x) |
| scale | index-nest check | - | ≤ 5x | PASS | no counter reached the floor |
| scale | index-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | index-nest build | 4.07x | ≤ 5x | PASS | hashes 3276 → 13320 (4.07x, limit 5.00x) |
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
| recheck-precision | modules rechecked, public signature edit | 4 | ≤ 3 | FAIL | m004 and its dependents |
| errors-per-run | semantic: 10 mistakes reported once | 10 of 10 | all, once | PASS | 0 reported twice or more; 0 on other lines |
| errors-per-run | mixed: 10 mistakes reported once | 10 of 10 | all, once | PASS | 0 reported twice or more; 0 on other lines |
| diag-location | diagnostics on the mistake's line | 98.5% | ≥ 95.0% | PASS | 67 of 68; misses: operator-line-break@9 |
| fixit-safety | fix-its that add no error | 100.0% | ≥ 100.0% | PASS | 37 of 37 safe |
| fmt | hd fmt, 10k lines | 33 ms | ≤ 200 ms | PASS |  |
| fmt | second hd fmt changes nothing | no change | idempotent | PASS |  |
| check-cost | checked run time / unchecked run time | 2.26x | ≤ 1.30x | FAIL | median of 7 interleaved paired ratios; checked 362 ms, unchecked 158 ms |
| dev-speed | geomean dev / optimized | 1.80x | ≤ 4.00x | PASS | fib 1.02x, sum 2.40x, string-build 1.93x, map 1.27x, sort 3.17x |
| dev-speed | worst case dev / optimized | 3.17x | ≤ 10.00x | PASS | sort |

## Pillar 2

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| resources | warm check, 10k lines: CPU time | 0.0 ms | ≤ 200 ms | PASS |  |
| resources | warm check, 10k lines: peak RSS | 25.9 MB | ≤ 50.0 MB | PASS |  |
| resources | check, small, cold | 0.19 CPU-s, 91.0 MB | completes ≤ 30 s | PASS | wall 124 ms |
| resources | check, small, warm | 0.00 CPU-s, 25.9 MB | completes ≤ 30 s | PASS | wall 10 ms |
| resources | test, small, cold | 1.11 CPU-s, 180.1 MB | completes ≤ 30 s | PASS | wall 606 ms |
| resources | test, small, warm | 0.02 CPU-s, 44.5 MB | completes ≤ 30 s | PASS | wall 22 ms |
| resources | build, small, cold | 0.95 CPU-s, 163.2 MB | completes ≤ 30 s | PASS | wall 516 ms |
| resources | build, small, warm | 0.00 CPU-s, 23.7 MB | completes ≤ 30 s | PASS | wall 7.0 ms |
| resources | check, 10k, cold | 0.41 CPU-s, 125.5 MB | completes ≤ 30 s | PASS | wall 232 ms |
| resources | check, 10k, warm | 0.00 CPU-s, 25.9 MB | completes ≤ 30 s | PASS | wall 8.0 ms |
| resources | test, 10k, cold | 1.70 CPU-s, 227.2 MB | completes ≤ 30 s | PASS | wall 987 ms |
| resources | test, 10k, warm | 0.07 CPU-s, 63.6 MB | completes ≤ 30 s | PASS | wall 51 ms |
| resources | build, 10k, cold | 0.95 CPU-s, 163.6 MB | completes ≤ 30 s | PASS | wall 516 ms |
| resources | build, 10k, warm | 0.00 CPU-s, 26.1 MB | completes ≤ 30 s | PASS | wall 8.0 ms |
| resources | check, 50k, cold | 1.37 CPU-s, 278.0 MB | completes ≤ 150 s | PASS | wall 730 ms |
| resources | check, 50k, warm | 0.01 CPU-s, 32.1 MB | completes ≤ 150 s | PASS | wall 12 ms |
| resources | test, 50k, cold | 4.09 CPU-s, 451.8 MB | completes ≤ 150 s | PASS | wall 2561 ms |
| resources | test, 50k, warm | 0.24 CPU-s, 118.4 MB | completes ≤ 150 s | PASS | wall 145 ms |
| resources | build, 50k, cold | 1.01 CPU-s, 174.0 MB | completes ≤ 150 s | PASS | wall 556 ms |
| resources | build, 50k, warm | 0.01 CPU-s, 30.4 MB | completes ≤ 150 s | PASS | wall 11 ms |
| long-session | RSS growth, REPL inputs 100 to 1000 | 716.0 MB | ≤ 22.0 MB | FAIL | RSS 136.5 MB at input 100, 852.5 MB at input 1000; build per input 126 ms at 50, 1187 ms at 1000; 4 KiB pages |
| startup | hd --version: wall time | 3.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: peak RSS | 9.5 MB | ≤ 10.0 MB | PASS |  |
| startup | hd check empty.hd, just written: wall time | 5.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: peak RSS | 16.9 MB | ≤ 10.0 MB | FAIL |  |
| startup | hd check empty.hd, settled: wall time | 5.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: peak RSS | 16.5 MB | ≤ 10.0 MB | FAIL |  |
| concurrency | p95 latency at N = 4 vs N = 1 | 1.47x | ≤ 1.50x | PASS | p95 133 ms at N = 1; 4 cores; total CPU 360 ms |
| concurrency | p95 latency at N = 16 vs N = 1 | 2.88x | ≤ 6.00x | PASS | p95 133 ms at N = 1; 4 cores; total CPU 940 ms |
| concurrency | total CPU growth exponent, N = 1 to 16 | 0.54 | &lt; 1.00 (sublinear) | PASS | 210 ms at N = 1, 940 ms at N = 16 |
| disk | artifacts per worktree | 0.0 MB | ≤ 10.0 MB | PASS | 10 files; HD_CACHE 18.5 MB, shared per user, not counted |
| disk | toolchain, once per machine | 35.6 MB | recorded, no target | PASS | toolchain files: /home/runner/work/hd-lang/hd-lang/target/dist/hd |
| parallel-speedup | speedup, 50k lines, 4 threads vs 1 | 2.19x | ≥ 2.40x | FAIL | by --jobs |
| cache-contention | dependency cache, 8 concurrent fetches: no corruption | intact | no corruption | PASS |  |
| cache-contention | dependency cache, 8 concurrent fetches: fetched once | 16 | ≤ 2, one check's connections | FAIL | connections to the remote |
| cache-contention | compilation cache, 8 concurrent checks: no corruption | intact | no corruption | PASS |  |
| cache-contention | compilation cache, 8 concurrent checks: written once | 241 files | the files of one check's cache | FAIL | one check alone: 36 files |
| cache-growth | cache size after 100 edits, cap 5 MB | 13.7 MB | ≤ 5.0 MB | FAIL | cap set by HD_CACHE_MAX_SIZE |
| io-per-check | source files read, warm check after one edit | 1 | ≤ 1 | PASS | 80 stat'ed; 79 source files; edited src/m039.hd |
| fetch-dedup | connections to the remote, 4 worktrees | 2 | = the first worktree's | PASS | the first worktree's: 2 |

## Pillar 3

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| proptest-perf | property cases per second | 85k/s | ≥ 100k/s | FAIL | 6000 extra cases took 71 ms; hd test, median of 3 |
| proptest-perf | time to shrink a known failure | 7.0 ms | ≤ 1000 ms | PASS | shrink=500 minus shrink=0, median of 3 |
| unit-test-perf | 1,000 unit tests, warm | 59 ms | ≤ 1000 ms | PASS | the run reports 1000 of 1000 passed |
| unit-test-perf | overhead per unit test | 0.0 ms | ≤ 1.0 ms | PASS | 100 tests: 21 ms |
| integration-test-perf | setup per integration test program | 1.1 ms | ≤ 20 ms | PASS | 10 programs: 33 ms for 21 tests, 1.6 ms per test |
| integration-test-perf | total time growth in programs | 0.399 | exponent &lt; 1 (sublinear) | PASS | beyond the 0-program run: 10 ms at 2, 19 ms at 10 programs |
| integration-test-perf | cost per doc test | 5.4 ms | ≤ 20 ms | PASS | 10 doc tests: 69 ms; the run reports 11 of 11 passed |
| runtime | geomean hd / Node | 0.39x | ≤ 1.50x | PASS | 5 cases |
| runtime | fib: hd / Node | 0.68x | ≤ 3.00x | PASS | hd 5.8 ms (p10 5.8, p90 6.6), Node 8.6 ms, Python 86 ms; release build, run as hd FILE.cwasm |
| runtime | sum: hd / Node | 0.10x | ≤ 3.00x | PASS | hd 5.8 ms (p10 5.8, p90 5.8), Node 58 ms, Python 289 ms; release build, run as hd FILE.cwasm |
| runtime | string-build: hd / Node | 0.47x | ≤ 3.00x | PASS | hd 3.6 ms (p10 3.6, p90 3.6), Node 7.6 ms, Python 13 ms; release build, run as hd FILE.cwasm |
| runtime | map: hd / Node | 0.68x | ≤ 3.00x | PASS | hd 5.1 ms (p10 5.1, p90 5.4), Node 7.6 ms, Python 17 ms; release build, run as hd FILE.cwasm |
| runtime | sort: hd / Node | 0.40x | ≤ 3.00x | PASS | hd 9.9 ms (p10 9.8, p90 10), Node 25 ms, Python 18 ms; release build, run as hd FILE.cwasm |
| allocations | counted loop, bytes per iteration | 0.00 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | list loop, bytes per iteration | 0.05 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | map loop, bytes per iteration | 0.00 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | iterator chain, bytes per iteration | 0.06 B/iter | ≤ 1 allocation (≤ 32 B/iter) | PASS | release build, run as hd FILE.wasm |
| size-startup-heap | tiny program, release Wasm size | 5153 B | ≤ 2048 B | FAIL | benchmarks: fib 4852 B, sum 4625 B, string-build 7994 B, map 6721 B, sort 13472 B |
| size-startup-heap | tiny program, start to first output | 4.0 ms | ≤ 5.0 ms | PASS | release build, run as hd FILE.cwasm |
| size-startup-heap | peak heap, map: hd / Node | 0.50x | ≤ 2.00x | PASS | hd +6.9 MB, Node +13.8 MB over an empty program |
| size-startup-heap | peak heap, string-build: hd / Node | 0.13x | ≤ 2.00x | PASS | hd +2.6 MB, Node +19.6 MB over an empty program |
| host-call-overhead | Console println, per call | 2.0 µs | ≤ 1.0 µs | FAIL | 100000 calls; release build, run as hd FILE.cwasm |
| host-call-overhead | Fs read_text!, per call | 4.8 µs | ≤ 10 µs | PASS | 10000 calls; release build, run as hd FILE.cwasm |
| host-call-overhead | serde boundary (list_dir!), per call | 9.9 µs | ≤ 5.0 µs | FAIL | 10000 calls; release build, run as hd FILE.cwasm |
| suspension-overhead | await of a ready value, per await | 0.00 ns | ≤ 100 ns | PASS | 0.00 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | all! of two ready tasks, throughput | 9.5M/s | ≥ 1.0M/s | PASS | 210 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | race! of two ready tasks, throughput | 6.0M/s | ≥ 1.0M/s | PASS | 335 ns per iteration; release build, run as hd FILE.cwasm |
| serde-throughput | JSON encode, hd / Node MB/s | 0.16x | ≥ 0.50x | FAIL | median of 7 interleaved paired ratios; hd 82 MB/s (45488 B document), Node 517 MB/s; HD work 332 ms over 630 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| serde-throughput | JSON decode, hd / Node MB/s | 0.19x | ≥ 0.50x | FAIL | median of 7 interleaved paired ratios; hd 33 MB/s (45488 B document), Node 171 MB/s; HD work 439 ms over 330 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | string build, hd / Node MB/s | 2.07x | ≥ 0.50x | PASS | median of 7 interleaved paired ratios; hd 265 MB/s (1088890 B document), Node 130 MB/s; HD work 509 ms over 130 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | split, hd / Node MB/s | 1.28x | ≥ 0.50x | PASS | median of 7 interleaved paired ratios; hd 390 MB/s (1088890 B document), Node 305 MB/s; HD work 453 ms over 170 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | regex find_all, hd / Node MB/s | 0.37x | ≥ 0.50x | FAIL | median of 7 interleaved paired ratios; hd 36 MB/s (1088890 B document), Node 97 MB/s; HD work 583 ms over 20 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| dead-code | Wasm bytes per 1,000 lines | 5405 B | ≤ 10240 B | PASS | 11788 B at 1075 lines, 60442 B at 10076 lines; release build, run as hd FILE.wasm |
| dead-code | no unused std in the program | none | none | PASS | 894 B either way; checked sizes, and import and export names |
| long-run-memory | RSS growth after warm-up, 1 min | 0.0 MB | ≤ 10.0 MB | PASS | 11688000 requests; RSS 29.5 MB after warm-up, 29.5 MB at the end; release build, run as hd FILE.cwasm |

## Correctness gate

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| conformance | pass rate, known failures excluded | 100.0% | ≥ 100.0% | PASS | 10163 of 10163 unlisted cases passed |
| conformance | listed known failures | 0 | ≤ 0 | PASS | KNOWN_FAILURES.tsv |
| incremental-soundness | incremental equals clean, after each edit | 100.0% | ≥ 100.0% | PASS | 20 of 20 runs matched over 16 edits |

## Recent runs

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
