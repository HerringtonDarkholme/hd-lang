# Daily goal metrics

Finished: 2026-12-16T11:02:42.921Z. Commit: 618290e036a48063da1b898938cd1caa5b9786f3.
Machine: ubuntu-latest, 4 CPUs (INTEL(R) XEON(R) PLATINUM 8573C).
Compiler: target/dist/hd.

301 passed, 15 failed, 0 n/a.

Timing movements of 10% or less are flagged as noise, not regressions.

## Changed since the previous run

- edit-latency: p50 check after an edit: pass 33 ms → pass 44 ms
- edit-latency: p95 check after an edit: pass 38 ms → pass 49 ms
- cold-check: median cold check, 10k lines: pass 190 ms → pass 276 ms
- test-latency: median edit-then-test: pass 95 ms → pass 141 ms
- pathological: overlapping-from: time at 4x: pass 118 ms → pass 166 ms
- pathological: deep-blocks: time at 4x: pass 109 ms → pass 144 ms
- pathological: deep-parens: time at 4x: pass 99 ms → pass 145 ms
- pathological: method-chain: time at 4x: pass 100 ms → pass 144 ms
- pathological: iterator-chain: time at 4x: pass 99 ms → pass 149 ms
- pathological: wide-list-literal: time at 4x: pass 193 ms → pass 235 ms
- pathological: large-enum-match: time at 4x: pass 96 ms → pass 155 ms
- pathological: deep-generic: time at 4x: pass 106 ms → pass 158 ms
- pathological: question-chain: time at 4x: pass 102 ms → pass 149 ms
- pathological: big-file: time at 4x: pass 216 ms → pass 337 ms
- pathological: big-file: growth exponent: pass 1.26 → pass 1.02
- fmt: hd fmt, 10k lines: pass 25 ms → pass 32 ms
- check-cost: checked run time / unchecked run time: fail 2.27x → fail 2.57x
- long-session: RSS growth, REPL inputs 100 to 1000: fail 35.2 MB → pass 15.0 MB
- startup: hd check empty.hd, just written: wall time: pass 4.0 ms → pass 5.0 ms
- startup: hd check empty.hd, settled: wall time: pass 3.0 ms → pass 5.0 ms
- parallel-speedup: speedup, 50k lines, 4 threads vs 1: fail 2.06x → fail 2.30x
- proptest-perf: property cases per second: pass 120k/s → fail 77k/s
- proptest-perf: time to shrink a known failure: pass 1.0 ms → pass 4.0 ms
- unit-test-perf: 1,000 unit tests, warm: pass 43 ms → pass 64 ms
- integration-test-perf: setup per integration test program: pass 1.2 ms → pass 1.4 ms
- integration-test-perf: total time growth in programs: pass 0.537 → pass 0.456
- integration-test-perf: cost per doc test: pass 3.1 ms → pass 5.1 ms
- runtime: sort: hd / Node: pass 0.21x → pass 0.24x
- allocations: list loop, bytes per iteration: pass 0.01 B/iter → pass 0.00 B/iter
- size-startup-heap: tiny program, start to first output: pass 2.0 ms → pass 3.0 ms
- size-startup-heap: peak heap, string-build: hd / Node: pass 0.14x → pass 0.12x
- host-call-overhead: Console println, per call: fail 2.4 µs → fail 1.9 µs
- host-call-overhead: Fs read_text!, per call: pass 7.6 µs → pass 4.3 µs
- host-call-overhead: serde boundary (list_dir!), per call: fail 14 µs → fail 9.9 µs
- suspension-overhead: all! of two ready tasks, throughput: pass 20.0M/s → pass 16.7M/s
- suspension-overhead: race! of two ready tasks, throughput: pass 12.9M/s → pass 9.8M/s
- serde-throughput: JSON decode, hd / Node MB/s: fail 0.26x → fail 0.29x
- text-throughput: split, hd / Node MB/s: pass 1.59x → pass 2.06x
- dead-code: Wasm bytes per 1,000 lines: pass 9582 B → pass 8329 B
- conformance: pass rate, known failures excluded: pass 100.0% → fail 100.0%

## Pillar 1

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| edit-latency | p50 check after an edit | 44 ms | ≤ 50 ms | PASS |  |
| edit-latency | p95 check after an edit | 49 ms | ≤ 200 ms | PASS |  |
| cold-check | median cold check, 10k lines | 276 ms | ≤ 1000 ms | PASS |  |
| test-latency | median edit-then-test | 141 ms | ≤ 300 ms | PASS |  |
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
| pathological | overlapping-from: time at 4x | 166 ms | ≤ 2000 ms | PASS |  |
| pathological | overlapping-from: peak RSS at 4x | 97.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | overlapping-from: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 150.0 → 166.0 ms, start-up 144.0 ms |
| pathological | deep-blocks: time at 4x | 144 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-blocks: peak RSS at 4x | 87.7 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-blocks: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 142.0 → 144.0 ms, start-up 144.0 ms |
| pathological | deep-parens: time at 4x | 145 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-parens: peak RSS at 4x | 87.6 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-parens: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 145.0 → 145.0 ms, start-up 144.0 ms |
| pathological | method-chain: time at 4x | 144 ms | ≤ 2000 ms | PASS |  |
| pathological | method-chain: peak RSS at 4x | 92.0 MB | ≤ 200.0 MB | PASS |  |
| pathological | method-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 146.0 → 144.0 ms, start-up 144.0 ms |
| pathological | iterator-chain: time at 4x | 149 ms | ≤ 2000 ms | PASS |  |
| pathological | iterator-chain: peak RSS at 4x | 91.6 MB | ≤ 200.0 MB | PASS |  |
| pathological | iterator-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 152.0 → 149.0 ms, start-up 144.0 ms |
| pathological | wide-list-literal: time at 4x | 235 ms | ≤ 2000 ms | PASS |  |
| pathological | wide-list-literal: peak RSS at 4x | 117.1 MB | ≤ 200.0 MB | PASS |  |
| pathological | wide-list-literal: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 181.0 → 235.0 ms, start-up 144.0 ms |
| pathological | large-enum-match: time at 4x | 155 ms | ≤ 2000 ms | PASS |  |
| pathological | large-enum-match: peak RSS at 4x | 91.5 MB | ≤ 200.0 MB | PASS |  |
| pathological | large-enum-match: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 144.0 → 155.0 ms, start-up 144.0 ms |
| pathological | deep-generic: time at 4x | 158 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-generic: peak RSS at 4x | 90.0 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-generic: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 142.0 → 158.0 ms, start-up 144.0 ms |
| pathological | question-chain: time at 4x | 149 ms | ≤ 2000 ms | PASS |  |
| pathological | question-chain: peak RSS at 4x | 93.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | question-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 149.0 → 149.0 ms, start-up 144.0 ms |
| pathological | big-file: time at 4x | 337 ms | ≤ 2000 ms | PASS |  |
| pathological | big-file: peak RSS at 4x | 131.8 MB | ≤ 200.0 MB | PASS |  |
| pathological | big-file: growth exponent | 1.02 | ≤ 1.30 | PASS | 2x→4x; 239.0 → 337.0 ms, start-up 144.0 ms |
| scale | fn-items check | 4.11x | ≤ 5x | PASS | hashes 169571 → 696089 (4.11x, limit 5.00x) |
| scale | fn-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 24500 → 98000 (4.00x, limit 5.00x) |
| scale | fn-items build | 4.05x | ≤ 5x | PASS | hashes 541326 → 2193216 (4.05x, limit 5.00x) |
| scale | bang-chain check | 4.11x | ≤ 5x | PASS | hashes 165157 → 677979 (4.11x, limit 5.00x) |
| scale | bang-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 20500 → 82000 (4.00x, limit 5.00x) |
| scale | bang-chain build | 4.05x | ≤ 5x | PASS | hashes 511349 → 2073361 (4.05x, limit 5.00x) |
| scale | struct-items check | 4.09x | ≤ 5x | PASS | hashes 179329 → 733986 (4.09x, limit 5.00x) |
| scale | struct-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 48000 → 192000 (4.00x, limit 5.00x) |
| scale | struct-items build | 4.02x | ≤ 5x | PASS | hashes 723088 → 2908671 (4.02x, limit 5.00x) |
| scale | enum-items check | 4.07x | ≤ 5x | PASS | hashes 461474 → 1878708 (4.07x, limit 5.00x) |
| scale | enum-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 94000 → 376000 (4.00x, limit 5.00x) |
| scale | enum-items build | 4.03x | ≤ 5x | PASS | hashes 1502561 → 6052341 (4.03x, limit 5.00x) |
| scale | trait-items check | 4.03x | ≤ 5x | PASS | hashes 843952 → 3397722 (4.03x, limit 5.00x) |
| scale | trait-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 90000 → 360000 (4.00x, limit 5.00x) |
| scale | trait-items build | 4.03x | ≤ 5x | PASS | hashes 1769127 → 7133897 (4.03x, limit 5.00x) |
| scale | impl-methods check | 4.14x | ≤ 5x | PASS | hashes 252464 → 1045630 (4.14x, limit 5.00x) |
| scale | impl-methods fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 34000 → 136000 (4.00x, limit 5.00x) |
| scale | impl-methods build | 4.06x | ≤ 5x | PASS | hashes 799899 → 3245496 (4.06x, limit 5.00x) |
| scale | traits-of-one-struct check | 4.05x | ≤ 5x | PASS | hashes 605389 → 2454405 (4.05x, limit 5.00x) |
| scale | traits-of-one-struct fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 58500 → 234000 (4.00x, limit 5.00x) |
| scale | traits-of-one-struct build | 4.06x | ≤ 5x | PASS | hashes 1218298 → 4940716 (4.06x, limit 5.00x) |
| scale | impls-of-one-trait check | 4.06x | ≤ 5x | PASS | hashes 532264 → 2163014 (4.06x, limit 5.00x) |
| scale | impls-of-one-trait fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 58500 → 234000 (4.00x, limit 5.00x) |
| scale | impls-of-one-trait build | 4.03x | ≤ 5x | PASS | hashes 1550984 → 6248278 (4.03x, limit 5.00x) |
| scale | operator-impls check | 4.04x | ≤ 5x | PASS | hashes 673577 → 2724428 (4.04x, limit 5.00x) |
| scale | operator-impls fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 92000 → 368000 (4.00x, limit 5.00x) |
| scale | operator-impls build | 4.03x | ≤ 5x | PASS | hashes 1601693 → 6451511 (4.03x, limit 5.00x) |
| scale | derive-items check | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | derive-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 82000 → 328000 (4.00x, limit 5.00x) |
| scale | derive-items build | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | dyn-values check | 4.04x | ≤ 5x | PASS | hashes 773781 → 3128762 (4.04x, limit 5.00x) |
| scale | dyn-values fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 62000 → 248000 (4.00x, limit 5.00x) |
| scale | dyn-values build | 4.00x | ≤ 5x | PASS | scope_probes 15500 → 62000 (4.00x, limit 5.00x) |
| scale | consts check | 4.19x | ≤ 5x | PASS | hashes 44952 → 188451 (4.19x, limit 5.00x) |
| scale | consts fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | consts build | 4.03x | ≤ 5x | PASS | hashes 263913 → 1063034 (4.03x, limit 5.00x) |
| scale | local-items check | 4.06x | ≤ 5x | PASS | hashes 518458 → 2106336 (4.06x, limit 5.00x) |
| scale | local-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 79500 → 318000 (4.00x, limit 5.00x) |
| scale | local-items build | 4.03x | ≤ 5x | PASS | hashes 1439225 → 5801347 (4.03x, limit 5.00x) |
| scale | syntax-items check | 4.01x | ≤ 5x | PASS | held_types 2394 → 9594 (4.01x, limit 5.00x) |
| scale | syntax-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 321000 → 1284000 (4.00x, limit 5.00x) |
| scale | syntax-items build | 4.01x | ≤ 5x | PASS | held_types 2394 → 9594 (4.01x, limit 5.00x) |
| scale | struct-chain check | 4.16x | ≤ 5x | PASS | hashes 123849 → 515257 (4.16x, limit 5.00x) |
| scale | struct-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 21000 → 84000 (4.00x, limit 5.00x) |
| scale | struct-chain-values check | 4.09x | ≤ 5x | PASS | hashes 99857 → 408779 (4.09x, limit 5.00x) |
| scale | struct-chain-values fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | struct-chain-values build | 4.00x | ≤ 5x | PASS | scope_probes 4900 → 19600 (4.00x, limit 5.00x) |
| scale | modules check | 4.02x | ≤ 5x | PASS | hashes 830039 → 3334027 (4.02x, limit 5.00x) |
| scale | modules fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 36000 → 144000 (4.00x, limit 5.00x) |
| scale | modules build | 4.02x | ≤ 5x | PASS | hashes 1209539 → 4863937 (4.02x, limit 5.00x) |
| scale | use-names check | 4.10x | ≤ 5x | PASS | hashes 178049 → 729146 (4.10x, limit 5.00x) |
| scale | use-names fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 36000 → 144000 (4.00x, limit 5.00x) |
| scale | use-names build | 4.05x | ≤ 5x | PASS | hashes 550530 → 2227342 (4.05x, limit 5.00x) |
| scale | generic-fns check | 4.08x | ≤ 5x | PASS | hashes 256284 → 1044856 (4.08x, limit 5.00x) |
| scale | generic-fns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 41500 → 166000 (4.00x, limit 5.00x) |
| scale | generic-fns build | 4.03x | ≤ 5x | PASS | hashes 933720 → 3763232 (4.03x, limit 5.00x) |
| scale | generic-params check | 4.02x | ≤ 5x | PASS | hashes 10204 → 40978 (4.02x, limit 5.00x) |
| scale | generic-params fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 1800 → 7200 (4.00x, limit 5.00x) |
| scale | generic-params build | 4.05x | ≤ 5x | PASS | hashes 21932 → 88897 (4.05x, limit 5.00x) |
| scale | param-bounds check | 4.08x | ≤ 5x | PASS | hashes 45340 → 185043 (4.08x, limit 5.00x) |
| scale | param-bounds fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 7100 → 28400 (4.00x, limit 5.00x) |
| scale | param-bounds build | 4.05x | ≤ 5x | PASS | hashes 56792 → 230059 (4.05x, limit 5.00x) |
| scale | type-defaults check | 4.01x | ≤ 5x | PASS | hashes 1022934 → 4101462 (4.01x, limit 5.00x) |
| scale | type-defaults fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 118000 → 472000 (4.00x, limit 5.00x) |
| scale | type-defaults build | 4.02x | ≤ 5x | PASS | hashes 2061314 → 8278070 (4.02x, limit 5.00x) |
| scale | alias-chain check | 4.00x | ≤ 5x | PASS | type_nodes 3399 → 13599 (4.00x, limit 5.00x) |
| scale | alias-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 9200 → 36800 (4.00x, limit 5.00x) |
| scale | alias-chain build | 4.00x | ≤ 5x | PASS | type_nodes 3399 → 13599 (4.00x, limit 5.00x) |
| scale | row-chain check | 4.09x | ≤ 5x | PASS | hashes 197667 → 808331 (4.09x, limit 5.00x) |
| scale | row-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 35000 → 140000 (4.00x, limit 5.00x) |
| scale | row-chain build | 4.04x | ≤ 5x | PASS | hashes 594599 → 2404618 (4.04x, limit 5.00x) |
| scale | row-traits check | 4.00x | ≤ 5x | PASS | scope_probes 2200 → 8800 (4.00x, limit 5.00x) |
| scale | row-traits fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 7400 → 29600 (4.00x, limit 5.00x) |
| scale | row-traits build | 4.00x | ≤ 5x | PASS | scope_probes 2200 → 8800 (4.00x, limit 5.00x) |
| scale | closures check | 4.04x | ≤ 5x | PASS | hashes 164278 → 663505 (4.04x, limit 5.00x) |
| scale | closures fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 28000 → 112000 (4.00x, limit 5.00x) |
| scale | closures build | 4.01x | ≤ 5x | PASS | hashes 883393 → 3543521 (4.01x, limit 5.00x) |
| scale | generic-local-fns check | 4.11x | ≤ 5x | PASS | hashes 205849 → 845153 (4.11x, limit 5.00x) |
| scale | generic-local-fns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 42000 → 168000 (4.00x, limit 5.00x) |
| scale | generic-local-fns build | 4.02x | ≤ 5x | PASS | hashes 1150612 → 4630256 (4.02x, limit 5.00x) |
| scale | let-statements check | 4.11x | ≤ 5x | PASS | hashes 32965 → 135444 (4.11x, limit 5.00x) |
| scale | let-statements fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 20000 → 80000 (4.00x, limit 5.00x) |
| scale | let-statements build | 4.10x | ≤ 5x | PASS | hashes 285881 → 1171108 (4.10x, limit 5.00x) |
| scale | matches check | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | matches fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 47000 → 188000 (4.00x, limit 5.00x) |
| scale | matches build | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | enum-arms check | 4.25x | ≤ 5x | PASS | hashes 54145 → 229910 (4.25x, limit 5.00x) |
| scale | enum-arms fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 22500 → 90000 (4.00x, limit 5.00x) |
| scale | enum-arms build | 4.05x | ≤ 5x | PASS | hashes 222205 → 899615 (4.05x, limit 5.00x) |
| scale | tuple-patterns check | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | tuple-patterns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 27500 → 110000 (4.00x, limit 5.00x) |
| scale | tuple-patterns build | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | range-patterns check | 4.08x | ≤ 5x | PASS | hashes 230526 → 940841 (4.08x, limit 5.00x) |
| scale | range-patterns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 59000 → 236000 (4.00x, limit 5.00x) |
| scale | range-patterns build | 4.03x | ≤ 5x | PASS | hashes 949674 → 3825526 (4.03x, limit 5.00x) |
| scale | wide-struct check | 4.13x | ≤ 5x | PASS | hashes 45330 → 187245 (4.13x, limit 5.00x) |
| scale | wide-struct fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 27000 → 108000 (4.00x, limit 5.00x) |
| scale | wide-struct build | 4.02x | ≤ 5x | PASS | hashes 275341 → 1105763 (4.02x, limit 5.00x) |
| scale | call-args check | 4.00x | ≤ 5x | PASS | type_nodes 400 → 1600 (4.00x, limit 5.00x) |
| scale | call-args fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 400 → 1600 (4.00x, limit 5.00x) |
| scale | call-args build | 4.00x | ≤ 5x | PASS | lexed_bytes 400 → 1600 (4.00x, limit 5.00x) |
| scale | binary-chain check | 4.00x | ≤ 5x | PASS | lexed_bytes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | binary-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | binary-chain build | 4.01x | ≤ 5x | PASS | hashes 37793 → 151426 (4.01x, limit 5.00x) |
| scale | interpolation check | 4.00x | ≤ 5x | PASS | lexed_bytes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | interpolation fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | interpolation build | 4.07x | ≤ 5x | PASS | hashes 908271 → 3693115 (4.07x, limit 5.00x) |
| scale | list-literal check | 4.00x | ≤ 5x | PASS | hashes 68871 → 275502 (4.00x, limit 5.00x) |
| scale | list-literal fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 6000 → 24000 (4.00x, limit 5.00x) |
| scale | list-literal build | 4.00x | ≤ 5x | PASS | join_work 500 → 2000 (4.00x, limit 5.00x) |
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
| scale | option-nest check | 4.19x | ≤ 5x | PASS | hashes 1811 → 7592 (4.19x, limit 5.00x) |
| scale | option-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | option-nest build | 4.00x | ≤ 5x | PASS | use_facts 1392 → 5568 (4.00x, limit 5.00x) |
| scale | list-type-nest check | 4.11x | ≤ 5x | PASS | hashes 5984 → 24576 (4.11x, limit 5.00x) |
| scale | list-type-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | list-type-nest build | 4.67x | ≤ 5x | PASS | hashes 433662 → 2024274 (4.67x, limit 5.00x) |
| scale | generic-nest check | 4.35x | ≤ 5x | PASS | hashes 1160 → 5041 (4.35x, limit 5.00x) |
| scale | generic-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-nest build | 4.79x | ≤ 5x | PASS | hashes 6410 → 30689 (4.79x, limit 5.00x) |
| scale | paren-nest check | 3.63x | ≤ 5x | PASS | allocs 387 → 1405 (3.63x, limit 5.00x) |
| scale | paren-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | paren-nest build | 3.77x | ≤ 5x | PASS | hashes 1246 → 4695 (3.77x, limit 5.00x) |
| scale | arith-nest check | 4.00x | ≤ 5x | PASS | hashes 420 → 1678 (4.00x, limit 5.00x) |
| scale | arith-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | arith-nest build | 4.69x | ≤ 5x | PASS | hashes 6473 → 30387 (4.69x, limit 5.00x) |
| scale | bool-nest check | 3.95x | ≤ 5x | PASS | hashes 377 → 1489 (3.95x, limit 5.00x) |
| scale | bool-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | bool-nest build | 4.30x | ≤ 5x | PASS | hashes 3877 → 16655 (4.30x, limit 5.00x) |
| scale | bit-nest check | 4.00x | ≤ 5x | PASS | lexed_bytes 512 → 2048 (4.00x, limit 5.00x) |
| scale | bit-nest fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 512 → 2048 (4.00x, limit 5.00x) |
| scale | bit-nest build | 4.16x | ≤ 5x | PASS | hashes 11611 → 48269 (4.16x, limit 5.00x) |
| scale | tuple-nest check | 4.00x | ≤ 5x | PASS | lexed_bytes 336 → 1344 (4.00x, limit 5.00x) |
| scale | tuple-nest fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 336 → 1344 (4.00x, limit 5.00x) |
| scale | tuple-nest build | 4.00x | ≤ 5x | PASS | lexed_bytes 336 → 1344 (4.00x, limit 5.00x) |
| scale | tuple-nest-string check | 4.00x | ≤ 5x | PASS | lexed_bytes 384 → 1536 (4.00x, limit 5.00x) |
| scale | tuple-nest-string fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 384 → 1536 (4.00x, limit 5.00x) |
| scale | tuple-nest-string build | 4.31x | ≤ 5x | PASS | control 406 → 1750 (4.31x, limit 5.00x) |
| scale | if-expr-nest check | 3.75x | ≤ 5x | PASS | hashes 361 → 1353 (3.75x, limit 5.00x) |
| scale | if-expr-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | if-expr-nest build | 3.87x | ≤ 5x | PASS | use_facts 718 → 2782 (3.87x, limit 5.00x) |
| scale | call-nest check | 3.82x | ≤ 5x | PASS | hashes 528 → 2019 (3.82x, limit 5.00x) |
| scale | call-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | call-nest build | 3.15x | ≤ 5x | PASS | hashes 4179 → 13168 (3.15x, limit 5.00x) |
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
| fmt | hd fmt, 10k lines | 32 ms | ≤ 200 ms | PASS |  |
| fmt | second hd fmt changes nothing | no change | idempotent | PASS |  |
| check-cost | checked run time / unchecked run time | 2.57x | ≤ 1.30x | FAIL | median of 7 interleaved paired ratios; checked 387 ms, unchecked 151 ms |
| dev-speed | geomean dev / optimized | 1.94x | ≤ 4.00x | PASS | fib 1.00x, sum 2.42x, string-build 2.77x, map 2.40x, sort 1.72x |
| dev-speed | worst case dev / optimized | 2.77x | ≤ 10.00x | PASS | string-build |

## Pillar 2

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| resources | warm check, 10k lines: CPU time | 0.0 ms | ≤ 200 ms | PASS |  |
| resources | warm check, 10k lines: peak RSS | 26.3 MB | ≤ 50.0 MB | PASS |  |
| resources | check, small, cold | 0.24 CPU-s, 94.1 MB | completes ≤ 30 s | PASS | wall 150 ms |
| resources | check, small, warm | 0.00 CPU-s, 24.1 MB | completes ≤ 30 s | PASS | wall 9.0 ms |
| resources | test, small, cold | 1.36 CPU-s, 186.0 MB | completes ≤ 30 s | PASS | wall 735 ms |
| resources | test, small, warm | 0.02 CPU-s, 44.8 MB | completes ≤ 30 s | PASS | wall 19 ms |
| resources | build, small, cold | 1.21 CPU-s, 178.7 MB | completes ≤ 30 s | PASS | wall 648 ms |
| resources | build, small, warm | 0.00 CPU-s, 26.3 MB | completes ≤ 30 s | PASS | wall 7.0 ms |
| resources | check, 10k, cold | 0.50 CPU-s, 130.2 MB | completes ≤ 30 s | PASS | wall 280 ms |
| resources | check, 10k, warm | 0.00 CPU-s, 26.3 MB | completes ≤ 30 s | PASS | wall 7.0 ms |
| resources | test, 10k, cold | 2.14 CPU-s, 256.2 MB | completes ≤ 30 s | PASS | wall 1229 ms |
| resources | test, 10k, warm | 0.06 CPU-s, 64.0 MB | completes ≤ 30 s | PASS | wall 42 ms |
| resources | build, 10k, cold | 1.24 CPU-s, 182.2 MB | completes ≤ 30 s | PASS | wall 665 ms |
| resources | build, 10k, warm | 0.00 CPU-s, 26.4 MB | completes ≤ 30 s | PASS | wall 8.0 ms |
| resources | check, 50k, cold | 1.76 CPU-s, 286.7 MB | completes ≤ 150 s | PASS | wall 927 ms |
| resources | check, 50k, warm | 0.01 CPU-s, 32.4 MB | completes ≤ 150 s | PASS | wall 11 ms |
| resources | test, 50k, cold | 5.74 CPU-s, 537.8 MB | completes ≤ 150 s | PASS | wall 3458 ms |
| resources | test, 50k, warm | 0.23 CPU-s, 114.7 MB | completes ≤ 150 s | PASS | wall 292 ms |
| resources | build, 50k, cold | 1.29 CPU-s, 190.9 MB | completes ≤ 150 s | PASS | wall 698 ms |
| resources | build, 50k, warm | 0.01 CPU-s, 32.3 MB | completes ≤ 150 s | PASS | wall 12 ms |
| long-session | RSS growth, REPL inputs 100 to 1000 | 15.0 MB | ≤ 22.0 MB | PASS | RSS 130.3 MB at input 100, 134.7 MB at input 1000; build per input 131 ms at 50, 113 ms at 1000; 4 KiB pages |
| startup | hd --version: wall time | 3.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: peak RSS | 9.7 MB | ≤ 10.0 MB | PASS |  |
| startup | hd check empty.hd, just written: wall time | 5.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: peak RSS | 17.3 MB | ≤ 10.0 MB | FAIL |  |
| startup | hd check empty.hd, settled: wall time | 5.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: peak RSS | 17.2 MB | ≤ 10.0 MB | FAIL |  |
| concurrency | script | - | completes | FAIL | metric worker ended before replying |
| disk | artifacts per worktree | 0.0 MB | ≤ 10.0 MB | PASS | 10 files; HD_CACHE 21.8 MB, shared per user, not counted |
| disk | toolchain, once per machine | 37.9 MB | recorded, no target | PASS | toolchain files: /home/runner/work/hd-lang/hd-lang/target/dist/hd |
| parallel-speedup | speedup, 50k lines, 4 threads vs 1 | 2.30x | ≥ 2.40x | FAIL | by --jobs |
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
| proptest-perf | property cases per second | 77k/s | ≥ 100k/s | FAIL | 6000 extra cases took 78 ms; hd test, median of 3 |
| proptest-perf | time to shrink a known failure | 4.0 ms | ≤ 1000 ms | PASS | shrink=500 minus shrink=0, median of 3 |
| unit-test-perf | 1,000 unit tests, warm | 64 ms | ≤ 1000 ms | PASS | the run reports 1000 of 1000 passed |
| unit-test-perf | overhead per unit test | 0.0 ms | ≤ 1.0 ms | PASS | 100 tests: 23 ms |
| integration-test-perf | setup per integration test program | 1.4 ms | ≤ 20 ms | PASS | 10 programs: 38 ms for 21 tests, 1.8 ms per test |
| integration-test-perf | total time growth in programs | 0.456 | exponent &lt; 1 (sublinear) | PASS | beyond the 0-program run: 12 ms at 2, 25 ms at 10 programs |
| integration-test-perf | cost per doc test | 5.1 ms | ≤ 20 ms | PASS | 10 doc tests: 69 ms; the run reports 11 of 11 passed |
| runtime | geomean hd / Node | 0.20x | ≤ 1.50x | PASS | 5 cases |
| runtime | fib: hd / Node | 0.42x | ≤ 3.00x | PASS | hd 3.4 ms (p10 3.3, p90 3.4), Node 8.0 ms; release build, run as hd FILE.cwasm |
| runtime | sum: hd / Node | 0.06x | ≤ 3.00x | PASS | hd 3.4 ms (p10 3.4, p90 3.5), Node 54 ms; release build, run as hd FILE.cwasm |
| runtime | string-build: hd / Node | 0.13x | ≤ 3.00x | PASS | hd 0.8 ms (p10 0.8, p90 0.8), Node 6.4 ms; release build, run as hd FILE.cwasm |
| runtime | map: hd / Node | 0.46x | ≤ 3.00x | PASS | hd 3.6 ms (p10 3.6, p90 3.8), Node 7.8 ms; release build, run as hd FILE.cwasm |
| runtime | sort: hd / Node | 0.24x | ≤ 3.00x | PASS | hd 5.0 ms (p10 5.0, p90 5.0), Node 21 ms; release build, run as hd FILE.cwasm |
| allocations | counted loop, bytes per iteration | 0.00 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | list loop, bytes per iteration | 0.00 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | map loop, bytes per iteration | 0.00 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | iterator chain, bytes per iteration | 0.00 B/iter | ≤ 1 allocation (≤ 32 B/iter) | PASS | release build, run as hd FILE.wasm |
| size-startup-heap | tiny program, release Wasm size | 5116 B | ≤ 2048 B | FAIL | benchmarks: fib 4720 B, sum 4550 B, string-build 7524 B, map 8263 B, sort 12093 B |
| size-startup-heap | tiny program, start to first output | 3.0 ms | ≤ 5.0 ms | PASS | release build, run as hd FILE.cwasm |
| size-startup-heap | peak heap, map: hd / Node | 0.53x | ≤ 2.00x | PASS | hd +7.3 MB, Node +13.8 MB over an empty program |
| size-startup-heap | peak heap, string-build: hd / Node | 0.12x | ≤ 2.00x | PASS | hd +2.4 MB, Node +19.6 MB over an empty program |
| host-call-overhead | Console println, per call | 1.9 µs | ≤ 1.0 µs | FAIL | 100000 calls; release build, run as hd FILE.cwasm |
| host-call-overhead | Fs read_text!, per call | 4.3 µs | ≤ 10 µs | PASS | 10000 calls; release build, run as hd FILE.cwasm |
| host-call-overhead | serde boundary (list_dir!), per call | 9.9 µs | ≤ 5.0 µs | FAIL | 10000 calls; release build, run as hd FILE.cwasm |
| suspension-overhead | await of a ready value, per await | 0.00 ns | ≤ 100 ns | PASS | 0.00 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | all! of two ready tasks, throughput | 16.7M/s | ≥ 1.0M/s | PASS | 120 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | race! of two ready tasks, throughput | 9.8M/s | ≥ 1.0M/s | PASS | 205 ns per iteration; release build, run as hd FILE.cwasm |
| serde-throughput | JSON encode, hd / Node MB/s | 0.26x | ≥ 0.50x | FAIL | median of 7 interleaved paired ratios; hd 146 MB/s (45488 B document), Node 561 MB/s; HD work 446 ms over 1500 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| serde-throughput | JSON decode, hd / Node MB/s | 0.29x | ≥ 0.50x | FAIL | median of 7 interleaved paired ratios; hd 59 MB/s (45488 B document), Node 204 MB/s; HD work 486 ms over 660 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | string build, hd / Node MB/s | 7.29x | ≥ 0.50x | PASS | median of 7 interleaved paired ratios; hd 1127 MB/s (1088890 B document), Node 155 MB/s; HD work 387 ms over 420 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | split, hd / Node MB/s | 2.06x | ≥ 0.50x | PASS | median of 7 interleaved paired ratios; hd 678 MB/s (1088890 B document), Node 330 MB/s; HD work 429 ms over 280 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | regex find_all, hd / Node MB/s | 0.57x | ≥ 0.50x | PASS | median of 7 interleaved paired ratios; hd 55 MB/s (1088890 B document), Node 97 MB/s; HD work 568 ms over 30 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| dead-code | Wasm bytes per 1,000 lines | 8329 B | ≤ 10240 B | PASS | 15639 B at 1075 lines, 90607 B at 10076 lines; release build, run as hd FILE.wasm |
| dead-code | no unused std in the program | none | none | PASS | 908 B either way; checked sizes, and import and export names |
| long-run-memory | RSS growth after warm-up, 1 min | 0.0 MB | ≤ 10.0 MB | PASS | 20456000 requests; RSS 25.8 MB after warm-up, 25.8 MB at the end; release build, run as hd FILE.cwasm |

## Correctness gate

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| conformance | pass rate, known failures excluded | 100.0% | ≥ 100.0% | FAIL | 10099 of 10100 unlisted cases passed |
| conformance | listed known failures | 0 | ≤ 0 | PASS | KNOWN_FAILURES.tsv |
| incremental-soundness | incremental equals clean, after each edit | 100.0% | ≥ 100.0% | PASS | 20 of 20 runs matched over 16 edits |

## Recent runs

- [2026-12-16T11](daily/2026-12-16T11.json)
- [2026-12-16T06](daily/2026-12-16T06.json)
- [2026-12-15T17](daily/2026-12-15T17.json)
- [2026-12-15T10](daily/2026-12-15T10.json)
- [2026-12-14T11](daily/2026-12-14T11.json)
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
