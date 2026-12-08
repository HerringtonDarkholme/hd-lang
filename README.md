# Daily goal metrics

Finished: 2026-12-08T23:44:48.231Z. Commit: 61fca44fc5418638063837e67c50c68c20e97a04.
Machine: ubuntu-latest, 4 CPUs (Intel(R) Xeon(R) 6975P-C).
Compiler: target/dist/hd.

300 passed, 18 failed, 0 n/a.

Timing movements of 10% or less are flagged as noise, not regressions.

## Changed since the previous run

- edit-latency: p50 check after an edit: pass 40 ms → pass 26 ms
- edit-latency: p95 check after an edit: pass 43 ms → pass 28 ms
- cold-check: median cold check, 10k lines: pass 252 ms → pass 178 ms
- test-latency: median edit-then-test: pass 119 ms → pass 86 ms
- pathological: overlapping-from: time at 4x: pass 156 ms → pass 112 ms
- pathological: deep-blocks: time at 4x: pass 142 ms → pass 99 ms
- pathological: deep-parens: time at 4x: pass 153 ms → pass 96 ms
- pathological: method-chain: time at 4x: pass 143 ms → pass 99 ms
- pathological: iterator-chain: time at 4x: pass 148 ms → pass 112 ms
- pathological: wide-list-literal: time at 4x: pass 146 ms → pass 108 ms
- pathological: large-enum-match: time at 4x: pass 143 ms → pass 100 ms
- pathological: deep-generic: time at 4x: pass 132 ms → pass 95 ms
- pathological: question-chain: time at 4x: pass 131 ms → pass 96 ms
- pathological: big-file: time at 4x: pass 257 ms → pass 171 ms
- pathological: big-file: growth exponent: fail 1.47 → pass noise
- fmt: hd fmt, 10k lines: pass 33 ms → pass 22 ms
- dev-speed: geomean dev / optimized: pass 1.72x → fail -
- dev-speed: worst case dev / optimized: pass 3.69x → fail -
- long-session: RSS growth, REPL inputs 100 to 1000: fail 37.4 MB → fail 42.5 MB
- startup: hd --version: wall time: pass 5.0 ms → pass 3.0 ms
- startup: hd check empty.hd, just written: wall time: pass 6.0 ms → pass 3.0 ms
- startup: hd check empty.hd, settled: wall time: pass 5.0 ms → pass 3.0 ms
- concurrency: p95 latency at N = 4 vs N = 1: fail 1.72x → pass 1.48x
- cache-growth: cache size after 100 edits, cap 5 MB: pass 4.4 MB → pass 4.9 MB
- proptest-perf: property cases per second: fail 83k/s → pass 143k/s
- proptest-perf: time to shrink a known failure: pass 1.0 ms → pass 2.0 ms
- unit-test-perf: 1,000 unit tests, warm: pass 71 ms → pass 35 ms
- unit-test-perf: overhead per unit test: pass 0.1 ms → pass 0.0 ms
- integration-test-perf: setup per integration test program: pass 1.4 ms → pass 1.0 ms
- integration-test-perf: total time growth in programs: pass 0.617 → pass 0.526
- integration-test-perf: cost per doc test: pass 5.4 ms → pass 3.8 ms
- runtime: fib: hd / Node: pass 0.70x → pass 0.84x
- runtime: sum: hd / Node: pass 0.06x → pass 0.08x
- runtime: string-build: hd / Node: pass 0.42x → pass 0.18x
- runtime: map: hd / Node: pass 0.63x → pass 0.51x
- runtime: sort: hd / Node: pass 0.25x → pass 0.31x
- size-startup-heap: tiny program, start to first output: pass 5.0 ms → pass 2.0 ms
- size-startup-heap: peak heap, string-build: hd / Node: pass 0.11x → pass 0.13x
- host-call-overhead: Console println, per call: fail 3.4 µs → fail 1.1 µs
- host-call-overhead: Fs read_text!, per call: pass 9.5 µs → pass 2.9 µs
- host-call-overhead: serde boundary (list_dir!), per call: fail 20 µs → fail 7.0 µs
- suspension-overhead: await of a ready value, per await: pass 5.0 ns → pass 0.00 ns
- suspension-overhead: all! of two ready tasks, throughput: pass 11.1M/s → pass 19.0M/s
- suspension-overhead: race! of two ready tasks, throughput: pass 7.4M/s → pass 13.3M/s
- text-throughput: string build, hd / Node MB/s: pass 2.52x → pass 5.72x
- text-throughput: split, hd / Node MB/s: pass 1.46x → pass 1.83x

## Pillar 1

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| edit-latency | p50 check after an edit | 26 ms | ≤ 50 ms | PASS |  |
| edit-latency | p95 check after an edit | 28 ms | ≤ 200 ms | PASS |  |
| cold-check | median cold check, 10k lines | 178 ms | ≤ 1000 ms | PASS |  |
| test-latency | median edit-then-test | 86 ms | ≤ 300 ms | PASS |  |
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
| pathological | overlapping-from: time at 4x | 112 ms | ≤ 2000 ms | PASS |  |
| pathological | overlapping-from: peak RSS at 4x | 97.4 MB | ≤ 200.0 MB | PASS |  |
| pathological | overlapping-from: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 102.0 → 112.0 ms, start-up 103.0 ms |
| pathological | deep-blocks: time at 4x | 99 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-blocks: peak RSS at 4x | 86.7 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-blocks: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 99.0 → 99.0 ms, start-up 103.0 ms |
| pathological | deep-parens: time at 4x | 96 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-parens: peak RSS at 4x | 87.6 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-parens: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 100.0 → 96.0 ms, start-up 103.0 ms |
| pathological | method-chain: time at 4x | 99 ms | ≤ 2000 ms | PASS |  |
| pathological | method-chain: peak RSS at 4x | 91.5 MB | ≤ 200.0 MB | PASS |  |
| pathological | method-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 99.0 → 99.0 ms, start-up 103.0 ms |
| pathological | iterator-chain: time at 4x | 112 ms | ≤ 2000 ms | PASS |  |
| pathological | iterator-chain: peak RSS at 4x | 89.2 MB | ≤ 200.0 MB | PASS |  |
| pathological | iterator-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 99.0 → 112.0 ms, start-up 103.0 ms |
| pathological | wide-list-literal: time at 4x | 108 ms | ≤ 2000 ms | PASS |  |
| pathological | wide-list-literal: peak RSS at 4x | 95.0 MB | ≤ 200.0 MB | PASS |  |
| pathological | wide-list-literal: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 103.0 → 108.0 ms, start-up 103.0 ms |
| pathological | large-enum-match: time at 4x | 100 ms | ≤ 2000 ms | PASS |  |
| pathological | large-enum-match: peak RSS at 4x | 89.3 MB | ≤ 200.0 MB | PASS |  |
| pathological | large-enum-match: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 100.0 → 100.0 ms, start-up 103.0 ms |
| pathological | deep-generic: time at 4x | 95 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-generic: peak RSS at 4x | 87.2 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-generic: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 95.0 → 95.0 ms, start-up 103.0 ms |
| pathological | question-chain: time at 4x | 96 ms | ≤ 2000 ms | PASS |  |
| pathological | question-chain: peak RSS at 4x | 89.3 MB | ≤ 200.0 MB | PASS |  |
| pathological | question-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 101.0 → 96.0 ms, start-up 103.0 ms |
| pathological | big-file: time at 4x | 171 ms | ≤ 2000 ms | PASS |  |
| pathological | big-file: peak RSS at 4x | 129.8 MB | ≤ 200.0 MB | PASS |  |
| pathological | big-file: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 124.0 → 171.0 ms, start-up 103.0 ms |
| scale | fn-items check | 4.11x | ≤ 5x | PASS | hashes 165806 → 680641 (4.11x, limit 5.00x) |
| scale | fn-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 24500 → 98000 (4.00x, limit 5.00x) |
| scale | fn-items build | 4.04x | ≤ 5x | PASS | hashes 526169 → 2125895 (4.04x, limit 5.00x) |
| scale | bang-chain check | 4.11x | ≤ 5x | PASS | hashes 160392 → 658531 (4.11x, limit 5.00x) |
| scale | bang-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 20500 → 82000 (4.00x, limit 5.00x) |
| scale | bang-chain build | 4.05x | ≤ 5x | PASS | hashes 493028 → 1995165 (4.05x, limit 5.00x) |
| scale | struct-items check | 4.11x | ≤ 5x | PASS | hashes 166218 → 682989 (4.11x, limit 5.00x) |
| scale | struct-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 48000 → 192000 (4.00x, limit 5.00x) |
| scale | struct-items build | 4.02x | ≤ 5x | PASS | hashes 694657 → 2790626 (4.02x, limit 5.00x) |
| scale | enum-items check | 4.08x | ≤ 5x | PASS | hashes 445041 → 1815924 (4.08x, limit 5.00x) |
| scale | enum-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 94000 → 376000 (4.00x, limit 5.00x) |
| scale | enum-items build | 4.02x | ≤ 5x | PASS | hashes 1451254 → 5839704 (4.02x, limit 5.00x) |
| scale | trait-items check | 4.02x | ≤ 5x | PASS | hashes 835713 → 3363326 (4.02x, limit 5.00x) |
| scale | trait-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 90000 → 360000 (4.00x, limit 5.00x) |
| scale | trait-items build | 4.02x | ≤ 5x | PASS | hashes 1807128 → 7261615 (4.02x, limit 5.00x) |
| scale | impl-methods check | 4.15x | ≤ 5x | PASS | hashes 235193 → 976203 (4.15x, limit 5.00x) |
| scale | impl-methods fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 34000 → 136000 (4.00x, limit 5.00x) |
| scale | impl-methods build | 4.05x | ≤ 5x | PASS | hashes 763161 → 3094209 (4.05x, limit 5.00x) |
| scale | traits-of-one-struct check | 4.06x | ≤ 5x | PASS | hashes 599608 → 2434968 (4.06x, limit 5.00x) |
| scale | traits-of-one-struct fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 58500 → 234000 (4.00x, limit 5.00x) |
| scale | traits-of-one-struct build | 4.03x | ≤ 5x | PASS | hashes 1187600 → 4790139 (4.03x, limit 5.00x) |
| scale | impls-of-one-trait check | 4.07x | ≤ 5x | PASS | hashes 528387 → 2150866 (4.07x, limit 5.00x) |
| scale | impls-of-one-trait fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 58500 → 234000 (4.00x, limit 5.00x) |
| scale | impls-of-one-trait build | 4.03x | ≤ 5x | PASS | hashes 1503876 → 6066344 (4.03x, limit 5.00x) |
| scale | operator-impls check | 4.04x | ≤ 5x | PASS | hashes 654225 → 2646006 (4.04x, limit 5.00x) |
| scale | operator-impls fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 92000 → 368000 (4.00x, limit 5.00x) |
| scale | operator-impls build | 4.02x | ≤ 5x | PASS | hashes 1552836 → 6245027 (4.02x, limit 5.00x) |
| scale | derive-items check | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | derive-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 82000 → 328000 (4.00x, limit 5.00x) |
| scale | derive-items build | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | dyn-values check | 4.05x | ≤ 5x | PASS | hashes 716021 → 2898048 (4.05x, limit 5.00x) |
| scale | dyn-values fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 62000 → 248000 (4.00x, limit 5.00x) |
| scale | dyn-values build | 4.02x | ≤ 5x | PASS | hashes 2281317 → 9174546 (4.02x, limit 5.00x) |
| scale | consts check | 4.20x | ≤ 5x | PASS | hashes 44064 → 184968 (4.20x, limit 5.00x) |
| scale | consts fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | consts build | 4.02x | ≤ 5x | PASS | hashes 279138 → 1122341 (4.02x, limit 5.00x) |
| scale | local-items check | 4.07x | ≤ 5x | PASS | hashes 496747 → 2020458 (4.07x, limit 5.00x) |
| scale | local-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 79500 → 318000 (4.00x, limit 5.00x) |
| scale | local-items build | 4.02x | ≤ 5x | PASS | hashes 1383854 → 5569628 (4.02x, limit 5.00x) |
| scale | syntax-items check | 4.00x | ≤ 5x | PASS | item_body_checks 1900 → 7600 (4.00x, limit 5.00x) |
| scale | syntax-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 319800 → 1279200 (4.00x, limit 5.00x) |
| scale | syntax-items build | 4.00x | ≤ 5x | PASS | item_body_checks 1900 → 7600 (4.00x, limit 5.00x) |
| scale | struct-chain check | 4.16x | ≤ 5x | PASS | hashes 123746 → 514941 (4.16x, limit 5.00x) |
| scale | struct-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 21000 → 84000 (4.00x, limit 5.00x) |
| scale | struct-chain-values check | 4.09x | ≤ 5x | PASS | hashes 98041 → 400906 (4.09x, limit 5.00x) |
| scale | struct-chain-values fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | struct-chain-values build | 4.00x | ≤ 5x | PASS | scope_probes 4900 → 19600 (4.00x, limit 5.00x) |
| scale | modules check | 4.02x | ≤ 5x | PASS | hashes 811702 → 3262425 (4.02x, limit 5.00x) |
| scale | modules fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 36000 → 144000 (4.00x, limit 5.00x) |
| scale | modules build | 4.02x | ≤ 5x | PASS | hashes 1179654 → 4741386 (4.02x, limit 5.00x) |
| scale | use-names check | 4.10x | ≤ 5x | PASS | hashes 171167 → 701271 (4.10x, limit 5.00x) |
| scale | use-names fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 36000 → 144000 (4.00x, limit 5.00x) |
| scale | use-names build | 4.03x | ≤ 5x | PASS | hashes 532381 → 2147784 (4.03x, limit 5.00x) |
| scale | generic-fns check | 4.02x | ≤ 5x | PASS | hashes 270149 → 1085970 (4.02x, limit 5.00x) |
| scale | generic-fns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 41500 → 166000 (4.00x, limit 5.00x) |
| scale | generic-fns build | 4.01x | ≤ 5x | PASS | hashes 942251 → 3780752 (4.01x, limit 5.00x) |
| scale | generic-params check | 4.00x | ≤ 5x | PASS | scope_probes 800 → 3200 (4.00x, limit 5.00x) |
| scale | generic-params fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 2500 → 10000 (4.00x, limit 5.00x) |
| scale | generic-params build | 4.00x | ≤ 5x | PASS | scope_probes 800 → 3200 (4.00x, limit 5.00x) |
| scale | param-bounds check | 4.00x | ≤ 5x | PASS | scope_probes 1200 → 4800 (4.00x, limit 5.00x) |
| scale | param-bounds fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 7100 → 28400 (4.00x, limit 5.00x) |
| scale | param-bounds build | 4.00x | ≤ 5x | PASS | scope_probes 1200 → 4800 (4.00x, limit 5.00x) |
| scale | type-defaults check | 4.00x | ≤ 5x | PASS | scope_probes 31000 → 124000 (4.00x, limit 5.00x) |
| scale | type-defaults fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 118000 → 472000 (4.00x, limit 5.00x) |
| scale | type-defaults build | 4.01x | ≤ 5x | PASS | hashes 2132685 → 8554206 (4.01x, limit 5.00x) |
| scale | alias-chain check | 4.00x | ≤ 5x | PASS | scope_probes 6000 → 24000 (4.00x, limit 5.00x) |
| scale | alias-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 9200 → 36800 (4.00x, limit 5.00x) |
| scale | alias-chain build | 4.00x | ≤ 5x | PASS | scope_probes 6000 → 24000 (4.00x, limit 5.00x) |
| scale | row-chain check | 4.09x | ≤ 5x | PASS | hashes 191454 → 783980 (4.09x, limit 5.00x) |
| scale | row-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 35000 → 140000 (4.00x, limit 5.00x) |
| scale | row-chain build | 4.04x | ≤ 5x | PASS | hashes 581441 → 2348278 (4.04x, limit 5.00x) |
| scale | row-traits check | 4.00x | ≤ 5x | PASS | scope_probes 2200 → 8800 (4.00x, limit 5.00x) |
| scale | row-traits fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 7400 → 29600 (4.00x, limit 5.00x) |
| scale | row-traits build | 4.00x | ≤ 5x | PASS | scope_probes 2200 → 8800 (4.00x, limit 5.00x) |
| scale | closures check | 4.01x | ≤ 5x | PASS | hashes 157624 → 632727 (4.01x, limit 5.00x) |
| scale | closures fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 28000 → 112000 (4.00x, limit 5.00x) |
| scale | closures build | 4.00x | ≤ 5x | PASS | hashes 897907 → 3591952 (4.00x, limit 5.00x) |
| scale | generic-local-fns check | 4.09x | ≤ 5x | PASS | hashes 214006 → 875651 (4.09x, limit 5.00x) |
| scale | generic-local-fns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 42000 → 168000 (4.00x, limit 5.00x) |
| scale | generic-local-fns build | 4.02x | ≤ 5x | PASS | hashes 1124400 → 4521788 (4.02x, limit 5.00x) |
| scale | let-statements check | 4.09x | ≤ 5x | PASS | hashes 33079 → 135339 (4.09x, limit 5.00x) |
| scale | let-statements fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 20000 → 80000 (4.00x, limit 5.00x) |
| scale | let-statements build | 4.10x | ≤ 5x | PASS | hashes 280674 → 1150680 (4.10x, limit 5.00x) |
| scale | matches check | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | matches fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 47000 → 188000 (4.00x, limit 5.00x) |
| scale | matches build | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | enum-arms check | 4.28x | ≤ 5x | PASS | hashes 50829 → 217599 (4.28x, limit 5.00x) |
| scale | enum-arms fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 22500 → 90000 (4.00x, limit 5.00x) |
| scale | enum-arms build | 4.05x | ≤ 5x | PASS | hashes 217376 → 881268 (4.05x, limit 5.00x) |
| scale | tuple-patterns check | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | tuple-patterns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 27500 → 110000 (4.00x, limit 5.00x) |
| scale | tuple-patterns build | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | range-patterns check | 4.09x | ≤ 5x | PASS | hashes 224700 → 918373 (4.09x, limit 5.00x) |
| scale | range-patterns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 59000 → 236000 (4.00x, limit 5.00x) |
| scale | range-patterns build | 4.02x | ≤ 5x | PASS | hashes 911345 → 3667692 (4.02x, limit 5.00x) |
| scale | wide-struct check | 4.15x | ≤ 5x | PASS | hashes 39560 → 164180 (4.15x, limit 5.00x) |
| scale | wide-struct fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 27000 → 108000 (4.00x, limit 5.00x) |
| scale | wide-struct build | 4.02x | ≤ 5x | PASS | hashes 260050 → 1044458 (4.02x, limit 5.00x) |
| scale | call-args check | 4.15x | ≤ 5x | PASS | hashes 4156 → 17238 (4.15x, limit 5.00x) |
| scale | call-args fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 2400 → 9600 (4.00x, limit 5.00x) |
| scale | call-args build | 4.05x | ≤ 5x | PASS | hashes 23053 → 93368 (4.05x, limit 5.00x) |
| scale | binary-chain check | 4.00x | ≤ 5x | PASS | lexed_bytes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | binary-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | binary-chain build | 4.03x | ≤ 5x | PASS | hashes 36013 → 145193 (4.03x, limit 5.00x) |
| scale | interpolation check | 4.00x | ≤ 5x | PASS | lexed_bytes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | interpolation fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | interpolation build | 4.04x | ≤ 5x | PASS | hashes 3902524 → 15759562 (4.04x, limit 5.00x) |
| scale | list-literal check | 4.00x | ≤ 5x | PASS | join_work 500 → 2000 (4.00x, limit 5.00x) |
| scale | list-literal fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 6000 → 24000 (4.00x, limit 5.00x) |
| scale | list-literal build | 4.11x | ≤ 5x | PASS | hashes 59043 → 242654 (4.11x, limit 5.00x) |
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
| scale | option-nest build | 4.09x | ≤ 5x | PASS | hashes 12847 → 52495 (4.09x, limit 5.00x) |
| scale | list-type-nest check | 4.59x | ≤ 5x | PASS | hashes 1182 → 5426 (4.59x, limit 5.00x) |
| scale | list-type-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | list-type-nest build | 3.89x | ≤ 5x | PASS | hashes 6199 → 24117 (3.89x, limit 5.00x) |
| scale | generic-nest check | 4.46x | ≤ 5x | PASS | hashes 1581 → 7057 (4.46x, limit 5.00x) |
| scale | generic-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-nest build | 4.38x | ≤ 5x | PASS | hashes 6991 → 30607 (4.38x, limit 5.00x) |
| scale | paren-nest check | 3.58x | ≤ 5x | PASS | allocs 339 → 1213 (3.58x, limit 5.00x) |
| scale | paren-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | paren-nest build | 3.73x | ≤ 5x | PASS | allocs 897 → 3349 (3.73x, limit 5.00x) |
| scale | arith-nest check | 4.01x | ≤ 5x | PASS | hashes 419 → 1679 (4.01x, limit 5.00x) |
| scale | arith-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | arith-nest build | 4.11x | ≤ 5x | PASS | hashes 7225 → 29693 (4.11x, limit 5.00x) |
| scale | bool-nest check | 3.95x | ≤ 5x | PASS | hashes 377 → 1490 (3.95x, limit 5.00x) |
| scale | bool-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | bool-nest build | 4.26x | ≤ 5x | PASS | hashes 3473 → 14787 (4.26x, limit 5.00x) |
| scale | bit-nest check | 4.00x | ≤ 5x | PASS | lexed_bytes 512 → 2048 (4.00x, limit 5.00x) |
| scale | bit-nest fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 512 → 2048 (4.00x, limit 5.00x) |
| scale | bit-nest build | 4.15x | ≤ 5x | PASS | hashes 11142 → 46268 (4.15x, limit 5.00x) |
| scale | tuple-nest check | 4.07x | ≤ 5x | PASS | hashes 1910 → 7778 (4.07x, limit 5.00x) |
| scale | tuple-nest fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 336 → 1344 (4.00x, limit 5.00x) |
| scale | tuple-nest build | 4.00x | ≤ 5x | PASS | lexed_bytes 336 → 1344 (4.00x, limit 5.00x) |
| scale | tuple-nest-string check | 4.04x | ≤ 5x | PASS | hashes 1931 → 7801 (4.04x, limit 5.00x) |
| scale | tuple-nest-string fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 384 → 1536 (4.00x, limit 5.00x) |
| scale | tuple-nest-string build | 4.31x | ≤ 5x | PASS | control 406 → 1750 (4.31x, limit 5.00x) |
| scale | if-expr-nest check | 3.73x | ≤ 5x | PASS | hashes 319 → 1191 (3.73x, limit 5.00x) |
| scale | if-expr-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | if-expr-nest build | 3.84x | ≤ 5x | PASS | use_facts 728 → 2792 (3.84x, limit 5.00x) |
| scale | call-nest check | 3.85x | ≤ 5x | PASS | hashes 522 → 2012 (3.85x, limit 5.00x) |
| scale | call-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | call-nest build | 2.97x | ≤ 5x | PASS | use_facts 365 → 1085 (2.97x, limit 5.00x) |
| scale | index-nest check | - | ≤ 5x | PASS | no counter reached the floor |
| scale | index-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | index-nest build | 3.95x | ≤ 5x | PASS | hashes 3389 → 13393 (3.95x, limit 5.00x) |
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
| fmt | hd fmt, 10k lines | 22 ms | ≤ 200 ms | PASS |  |
| fmt | second hd fmt changes nothing | no change | idempotent | PASS |  |
| check-cost | checked run time / unchecked run time | 2.36x | ≤ 1.30x | FAIL | median of 7 interleaved paired ratios; checked 274 ms, unchecked 116 ms |
| dev-speed | geomean dev / optimized | - | ≤ 4.00x | FAIL | optimized work is within noise: string-build (39.0 ms) |
| dev-speed | worst case dev / optimized | - | ≤ 10.00x | FAIL | optimized work is within noise: string-build (39.0 ms) |

## Pillar 2

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| resources | warm check, 10k lines: CPU time | 0.0 ms | ≤ 200 ms | PASS |  |
| resources | warm check, 10k lines: peak RSS | 26.3 MB | ≤ 50.0 MB | PASS |  |
| resources | check, small, cold | 0.14 CPU-s, 95.3 MB | completes ≤ 30 s | PASS | wall 94 ms |
| resources | check, small, warm | 0.00 CPU-s, 26.3 MB | completes ≤ 30 s | PASS | wall 5.0 ms |
| resources | test, small, cold | 0.85 CPU-s, 191.8 MB | completes ≤ 30 s | PASS | wall 466 ms |
| resources | test, small, warm | 0.01 CPU-s, 44.3 MB | completes ≤ 30 s | PASS | wall 14 ms |
| resources | build, small, cold | 0.76 CPU-s, 169.9 MB | completes ≤ 30 s | PASS | wall 410 ms |
| resources | build, small, warm | 0.00 CPU-s, 26.2 MB | completes ≤ 30 s | PASS | wall 5.0 ms |
| resources | check, 10k, cold | 0.33 CPU-s, 125.6 MB | completes ≤ 30 s | PASS | wall 185 ms |
| resources | check, 10k, warm | 0.00 CPU-s, 26.3 MB | completes ≤ 30 s | PASS | wall 6.0 ms |
| resources | test, 10k, cold | 1.27 CPU-s, 247.5 MB | completes ≤ 30 s | PASS | wall 739 ms |
| resources | test, 10k, warm | 0.04 CPU-s, 63.0 MB | completes ≤ 30 s | PASS | wall 36 ms |
| resources | build, 10k, cold | 0.77 CPU-s, 174.8 MB | completes ≤ 30 s | PASS | wall 416 ms |
| resources | build, 10k, warm | 0.00 CPU-s, 26.1 MB | completes ≤ 30 s | PASS | wall 7.0 ms |
| resources | check, 50k, cold | 1.06 CPU-s, 279.4 MB | completes ≤ 150 s | PASS | wall 562 ms |
| resources | check, 50k, warm | 0.00 CPU-s, 29.9 MB | completes ≤ 150 s | PASS | wall 9.0 ms |
| resources | test, 50k, cold | 3.20 CPU-s, 457.8 MB | completes ≤ 150 s | PASS | wall 1988 ms |
| resources | test, 50k, warm | 0.16 CPU-s, 119.2 MB | completes ≤ 150 s | PASS | wall 101 ms |
| resources | build, 50k, cold | 0.80 CPU-s, 183.9 MB | completes ≤ 150 s | PASS | wall 434 ms |
| resources | build, 50k, warm | 0.00 CPU-s, 32.2 MB | completes ≤ 150 s | PASS | wall 10 ms |
| long-session | RSS growth, REPL inputs 100 to 1000 | 42.5 MB | ≤ 22.0 MB | FAIL | RSS 127.2 MB at input 100, 154.2 MB at input 1000; build per input 81 ms at 50, 64 ms at 1000; 4 KiB pages |
| startup | hd --version: wall time | 3.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: peak RSS | 9.6 MB | ≤ 10.0 MB | PASS |  |
| startup | hd check empty.hd, just written: wall time | 3.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: peak RSS | 17.1 MB | ≤ 10.0 MB | FAIL |  |
| startup | hd check empty.hd, settled: wall time | 3.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: peak RSS | 16.9 MB | ≤ 10.0 MB | FAIL |  |
| concurrency | p95 latency at N = 4 vs N = 1 | 1.48x | ≤ 1.50x | PASS | p95 102 ms at N = 1; 4 cores; total CPU 260 ms |
| concurrency | p95 latency at N = 16 vs N = 1 | 2.77x | ≤ 6.00x | PASS | p95 102 ms at N = 1; 4 cores; total CPU 630 ms |
| concurrency | total CPU growth exponent, N = 1 to 16 | 0.49 | &lt; 1.00 (sublinear) | PASS | 160 ms at N = 1, 630 ms at N = 16 |
| disk | artifacts per worktree | 0.0 MB | ≤ 10.0 MB | PASS | 10 files; HD_CACHE 19.8 MB, shared per user, not counted |
| disk | toolchain, once per machine | 36.0 MB | recorded, no target | PASS | toolchain files: /home/runner/work/hd-lang/hd-lang/target/dist/hd |
| parallel-speedup | speedup, 50k lines, 4 threads vs 1 | 2.32x | ≥ 2.40x | FAIL | by --jobs |
| cache-contention | dependency cache, 8 concurrent fetches: no corruption | intact | no corruption | PASS |  |
| cache-contention | dependency cache, 8 concurrent fetches: fetched once | 16 | ≤ 2, one check's connections | FAIL | connections to the remote |
| cache-contention | compilation cache, 8 concurrent checks: no corruption | intact | no corruption | PASS |  |
| cache-contention | compilation cache, 8 concurrent checks: written once | 36 files | the files of one check's cache | PASS | one check alone: 36 files |
| cache-growth | cache size after 100 edits, cap 5 MB | 4.9 MB | ≤ 5.0 MB | PASS | cap set by HD_CACHE_MAX_SIZE |
| io-per-check | source files read, warm check after one edit | 1 | ≤ 1 | PASS | 80 stat'ed; 79 source files; edited src/m039.hd |
| fetch-dedup | connections to the remote, 4 worktrees | 2 | = the first worktree's | PASS | the first worktree's: 2 |

## Pillar 3

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| proptest-perf | property cases per second | 143k/s | ≥ 100k/s | PASS | 6000 extra cases took 42 ms; hd test, median of 3 |
| proptest-perf | time to shrink a known failure | 2.0 ms | ≤ 1000 ms | PASS | shrink=500 minus shrink=0, median of 3 |
| unit-test-perf | 1,000 unit tests, warm | 35 ms | ≤ 1000 ms | PASS | the run reports 1000 of 1000 passed |
| unit-test-perf | overhead per unit test | 0.0 ms | ≤ 1.0 ms | PASS | 100 tests: 13 ms |
| integration-test-perf | setup per integration test program | 1.0 ms | ≤ 20 ms | PASS | 10 programs: 24 ms for 21 tests, 1.1 ms per test |
| integration-test-perf | total time growth in programs | 0.526 | exponent &lt; 1 (sublinear) | PASS | beyond the 0-program run: 6.0 ms at 2, 14 ms at 10 programs |
| integration-test-perf | cost per doc test | 3.8 ms | ≤ 20 ms | PASS | 10 doc tests: 48 ms; the run reports 11 of 11 passed |
| runtime | geomean hd / Node | 0.28x | ≤ 1.50x | PASS | 5 cases |
| runtime | fib: hd / Node | 0.84x | ≤ 3.00x | PASS | hd 5.0 ms (p10 4.9, p90 5.0), Node 6.0 ms; release build, run as hd FILE.cwasm |
| runtime | sum: hd / Node | 0.08x | ≤ 3.00x | PASS | hd 3.2 ms (p10 3.2, p90 3.2), Node 42 ms; release build, run as hd FILE.cwasm |
| runtime | string-build: hd / Node | 0.18x | ≤ 3.00x | PASS | hd 0.8 ms (p10 0.8, p90 0.8), Node 4.2 ms; release build, run as hd FILE.cwasm |
| runtime | map: hd / Node | 0.51x | ≤ 3.00x | PASS | hd 2.8 ms (p10 2.8, p90 2.9), Node 5.6 ms; release build, run as hd FILE.cwasm |
| runtime | sort: hd / Node | 0.31x | ≤ 3.00x | PASS | hd 5.1 ms (p10 5.1, p90 5.2), Node 16 ms; release build, run as hd FILE.cwasm |
| allocations | counted loop, bytes per iteration | 0.00 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | list loop, bytes per iteration | 0.00 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | map loop, bytes per iteration | 0.00 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | iterator chain, bytes per iteration | 0.00 B/iter | ≤ 1 allocation (≤ 32 B/iter) | PASS | release build, run as hd FILE.wasm |
| size-startup-heap | tiny program, release Wasm size | 5128 B | ≤ 2048 B | FAIL | benchmarks: fib 4807 B, sum 4593 B, string-build 7448 B, map 6723 B, sort 11897 B |
| size-startup-heap | tiny program, start to first output | 2.0 ms | ≤ 5.0 ms | PASS | release build, run as hd FILE.cwasm |
| size-startup-heap | peak heap, map: hd / Node | 0.47x | ≤ 2.00x | PASS | hd +6.6 MB, Node +14.0 MB over an empty program |
| size-startup-heap | peak heap, string-build: hd / Node | 0.13x | ≤ 2.00x | PASS | hd +2.5 MB, Node +19.9 MB over an empty program |
| host-call-overhead | Console println, per call | 1.1 µs | ≤ 1.0 µs | FAIL | 100000 calls; release build, run as hd FILE.cwasm |
| host-call-overhead | Fs read_text!, per call | 2.9 µs | ≤ 10 µs | PASS | 10000 calls; release build, run as hd FILE.cwasm |
| host-call-overhead | serde boundary (list_dir!), per call | 7.0 µs | ≤ 5.0 µs | FAIL | 10000 calls; release build, run as hd FILE.cwasm |
| suspension-overhead | await of a ready value, per await | 0.00 ns | ≤ 100 ns | PASS | -5.0 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | all! of two ready tasks, throughput | 19.0M/s | ≥ 1.0M/s | PASS | 105 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | race! of two ready tasks, throughput | 13.3M/s | ≥ 1.0M/s | PASS | 150 ns per iteration; release build, run as hd FILE.cwasm |
| serde-throughput | JSON encode, hd / Node MB/s | 0.22x | ≥ 0.50x | FAIL | median of 7 interleaved paired ratios; hd 156 MB/s (45488 B document), Node 723 MB/s; HD work 467 ms over 1680 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| serde-throughput | JSON decode, hd / Node MB/s | 0.23x | ≥ 0.50x | FAIL | median of 7 interleaved paired ratios; hd 64 MB/s (45488 B document), Node 273 MB/s; HD work 490 ms over 720 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | string build, hd / Node MB/s | 5.72x | ≥ 0.50x | PASS | median of 7 interleaved paired ratios; hd 1298 MB/s (1088890 B document), Node 228 MB/s; HD work 448 ms over 560 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | split, hd / Node MB/s | 1.83x | ≥ 0.50x | PASS | median of 7 interleaved paired ratios; hd 861 MB/s (1088890 B document), Node 471 MB/s; HD work 410 ms over 340 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | regex find_all, hd / Node MB/s | 0.47x | ≥ 0.50x | FAIL | median of 7 interleaved paired ratios; hd 69 MB/s (1088890 B document), Node 146 MB/s; HD work 528 ms over 35 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| dead-code | Wasm bytes per 1,000 lines | 5206 B | ≤ 10240 B | PASS | 11537 B at 1075 lines, 58397 B at 10076 lines; release build, run as hd FILE.wasm |
| dead-code | no unused std in the program | none | none | PASS | 894 B either way; checked sizes, and import and export names |
| long-run-memory | RSS growth after warm-up, 1 min | 0.0 MB | ≤ 10.0 MB | PASS | 22260000 requests; RSS 25.1 MB after warm-up, 25.1 MB at the end; release build, run as hd FILE.cwasm |

## Correctness gate

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| conformance | pass rate, known failures excluded | 100.0% | ≥ 100.0% | PASS | 10282 of 10282 unlisted cases passed |
| conformance | listed known failures | 0 | ≤ 0 | PASS | KNOWN_FAILURES.tsv |
| incremental-soundness | incremental equals clean, after each edit | 100.0% | ≥ 100.0% | PASS | 20 of 20 runs matched over 16 edits |

## Recent runs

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
- [2026-11-28T20](daily/2026-11-28T20.json)
- [2026-11-28T05](daily/2026-11-28T05.json)
- [2026-11-27T21](daily/2026-11-27T21.json)
- [2026-11-27T06](daily/2026-11-27T06.json)
- [2026-11-26T21](daily/2026-11-26T21.json)
- [2026-11-26T06](daily/2026-11-26T06.json)
- [2026-11-25T21](daily/2026-11-25T21.json)
- [2026-11-25T06](daily/2026-11-25T06.json)
