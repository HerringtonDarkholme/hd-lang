# Daily goal metrics

Finished: 2026-12-18T03:21:34.352Z. Commit: 3b6d22757cf1613c3636d9e9646212b8343aebfb.
Machine: ubuntu-latest, 4 CPUs (AMD EPYC 9V45 96-Core Processor).
Compiler: target/dist/hd.

301 passed, 15 failed, 0 n/a.

Timing movements of 10% or less are flagged as noise, not regressions.

## Changed since the previous run

- edit-latency: p50 check after an edit: pass 30 ms → pass 26 ms
- edit-latency: p95 check after an edit: pass 37 ms → pass 28 ms
- cold-check: median cold check, 10k lines: pass 211 ms → pass 165 ms
- test-latency: median edit-then-test: pass 99 ms → pass 78 ms
- answer-size: hd doc of a data type: pass 153 B → fail -
- pathological: overlapping-from: time at 4x: pass 114 ms → pass 93 ms
- pathological: deep-blocks: time at 4x: pass 110 ms → pass 93 ms
- pathological: deep-parens: time at 4x: pass 111 ms → pass 83 ms
- pathological: method-chain: time at 4x: pass 111 ms → pass 84 ms
- pathological: wide-list-literal: time at 4x: pass 181 ms → pass 143 ms
- pathological: large-enum-match: time at 4x: pass 107 ms → pass 94 ms
- pathological: deep-generic: time at 4x: pass 102 ms → pass 88 ms
- pathological: question-chain: time at 4x: pass 104 ms → pass 87 ms
- pathological: big-file: time at 4x: pass 256 ms → pass 213 ms
- pathological: big-file: growth exponent: pass 1.21 → pass 1.05
- dev-speed: geomean dev / optimized: pass 2.01x → pass 2.26x
- long-session: RSS growth, REPL inputs 100 to 1000: fail 35.4 MB → fail 29.4 MB
- startup: hd --version: wall time: pass 3.0 ms → pass 2.0 ms
- startup: hd check empty.hd, just written: wall time: pass 3.0 ms → pass 4.0 ms
- startup: hd check empty.hd, settled: wall time: pass 3.0 ms → pass 4.0 ms
- proptest-perf: property cases per second: pass 113k/s → pass 128k/s
- proptest-perf: time to shrink a known failure: pass 3.0 ms → pass 2.0 ms
- unit-test-perf: 1,000 unit tests, warm: pass 33 ms → pass 38 ms
- integration-test-perf: setup per integration test program: pass 0.9 ms → pass 1.1 ms
- integration-test-perf: total time growth in programs: pass 0.348 → pass 0.399
- integration-test-perf: cost per doc test: pass 3.8 ms → pass 3.4 ms
- runtime: map: hd / Node: pass 0.41x → pass 0.33x
- allocations: counted loop, bytes per iteration: pass 0.02 B/iter → pass 0.00 B/iter
- size-startup-heap: peak heap, string-build: hd / Node: pass 0.12x → pass 0.14x
- host-call-overhead: Console println, per call: fail 1.1 µs → fail 2.3 µs
- host-call-overhead: Fs read_text!, per call: pass 2.8 µs → pass 7.7 µs
- host-call-overhead: serde boundary (list_dir!), per call: fail 7.0 µs → fail 14 µs
- serde-throughput: JSON decode, hd / Node MB/s: pass 0.54x → fail 0.49x
- text-throughput: string build, hd / Node MB/s: pass 6.52x → pass 7.51x
- text-throughput: regex find_all, hd / Node MB/s: pass 0.77x → pass 0.91x

## Pillar 1

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| edit-latency | p50 check after an edit | 26 ms | ≤ 50 ms | PASS |  |
| edit-latency | p95 check after an edit | 28 ms | ≤ 200 ms | PASS |  |
| cold-check | median cold check, 10k lines | 165 ms | ≤ 1000 ms | PASS |  |
| test-latency | median edit-then-test | 78 ms | ≤ 300 ms | PASS |  |
| mistakes | programs with exactly one diagnostic | 100.0% | ≥ 95.0% | PASS | 67 of 67 |
| mistakes | one diagnostic with the expected code | 100.0% | ≥ 95.0% | PASS | 67 of 67 |
| mistakes | fix-it makes hd check pass | 53.7% | ≥ 80.0% | FAIL | 36 of 67 resolved; 36 offered a fix-it |
| mistakes | largest diagnostic text (bytes / 4) | 70 tokens | ≤ 60 tokens | FAIL | largest: mut-on-binding-type; median 35 tokens, 140 B; 63 of 67 within |
| mistakes | largest diagnostic JSON (bytes / 4) | 184 tokens | ≤ 60 tokens | FAIL | largest: interpolate-optional, 735 B; median 76 tokens, 303 B; 67 diagnostics |
| answer-size | hd doc of a data type | - | ≤ 1000 B | FAIL | hd doc failed: error: `hd doc m001.Item1`: no documented item has this name; candidates: pkg |
| answer-size | one failing hd test, text | 319 B | ≤ 800 B | PASS |  |
| answer-size | one failing test, JSON object | 139 B | ≤ 400 B | PASS |  |
| answer-size | one diagnostic, JSON object | 159 B | ≤ 600 B | PASS |  |
| determinism | inputs with byte-identical output | 8 of 8 | all identical | PASS |  |
| pathological | overlapping-from: time at 4x | 93 ms | ≤ 2000 ms | PASS |  |
| pathological | overlapping-from: peak RSS at 4x | 98.1 MB | ≤ 200.0 MB | PASS |  |
| pathological | overlapping-from: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 99.0 → 93.0 ms, start-up 91.0 ms |
| pathological | deep-blocks: time at 4x | 93 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-blocks: peak RSS at 4x | 87.6 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-blocks: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 85.0 → 93.0 ms, start-up 91.0 ms |
| pathological | deep-parens: time at 4x | 83 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-parens: peak RSS at 4x | 89.8 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-parens: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 90.0 → 83.0 ms, start-up 91.0 ms |
| pathological | method-chain: time at 4x | 84 ms | ≤ 2000 ms | PASS |  |
| pathological | method-chain: peak RSS at 4x | 93.4 MB | ≤ 200.0 MB | PASS |  |
| pathological | method-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 86.0 → 84.0 ms, start-up 91.0 ms |
| pathological | iterator-chain: time at 4x | 106 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | iterator-chain: peak RSS at 4x | 91.7 MB | ≤ 200.0 MB | PASS |  |
| pathological | iterator-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 83.0 → 106.0 ms, start-up 91.0 ms |
| pathological | wide-list-literal: time at 4x | 143 ms | ≤ 2000 ms | PASS |  |
| pathological | wide-list-literal: peak RSS at 4x | 121.4 MB | ≤ 200.0 MB | PASS |  |
| pathological | wide-list-literal: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 107.0 → 143.0 ms, start-up 91.0 ms |
| pathological | large-enum-match: time at 4x | 94 ms | ≤ 2000 ms | PASS |  |
| pathological | large-enum-match: peak RSS at 4x | 93.8 MB | ≤ 200.0 MB | PASS |  |
| pathological | large-enum-match: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 89.0 → 94.0 ms, start-up 91.0 ms |
| pathological | deep-generic: time at 4x | 88 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-generic: peak RSS at 4x | 88.4 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-generic: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 94.0 → 88.0 ms, start-up 91.0 ms |
| pathological | question-chain: time at 4x | 87 ms | ≤ 2000 ms | PASS |  |
| pathological | question-chain: peak RSS at 4x | 95.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | question-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 89.0 → 87.0 ms, start-up 91.0 ms |
| pathological | big-file: time at 4x | 213 ms | ≤ 2000 ms | PASS |  |
| pathological | big-file: peak RSS at 4x | 135.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | big-file: growth exponent | 1.05 | ≤ 1.30 | PASS | 2x→4x; 150.0 → 213.0 ms, start-up 91.0 ms |
| scale | fn-items check | 4.11x | ≤ 5x | PASS | hashes 169571 → 696201 (4.11x, limit 5.00x) |
| scale | fn-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 24500 → 98000 (4.00x, limit 5.00x) |
| scale | fn-items build | 4.05x | ≤ 5x | PASS | hashes 542350 → 2197353 (4.05x, limit 5.00x) |
| scale | bang-chain check | 4.11x | ≤ 5x | PASS | hashes 165157 → 678091 (4.11x, limit 5.00x) |
| scale | bang-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 20500 → 82000 (4.00x, limit 5.00x) |
| scale | bang-chain build | 4.05x | ≤ 5x | PASS | hashes 512350 → 2077473 (4.05x, limit 5.00x) |
| scale | struct-items check | 4.09x | ≤ 5x | PASS | hashes 179553 → 733985 (4.09x, limit 5.00x) |
| scale | struct-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 48000 → 192000 (4.00x, limit 5.00x) |
| scale | struct-items build | 4.02x | ≤ 5x | PASS | hashes 728561 → 2929390 (4.02x, limit 5.00x) |
| scale | enum-items check | 4.07x | ≤ 5x | PASS | hashes 461698 → 1878826 (4.07x, limit 5.00x) |
| scale | enum-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 94000 → 376000 (4.00x, limit 5.00x) |
| scale | enum-items build | 4.03x | ≤ 5x | PASS | hashes 1516542 → 6107479 (4.03x, limit 5.00x) |
| scale | trait-items check | 4.03x | ≤ 5x | PASS | hashes 844564 → 3399897 (4.03x, limit 5.00x) |
| scale | trait-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 90000 → 360000 (4.00x, limit 5.00x) |
| scale | trait-items build | 4.03x | ≤ 5x | PASS | hashes 1771096 → 7141874 (4.03x, limit 5.00x) |
| scale | impl-methods check | 4.14x | ≤ 5x | PASS | hashes 252688 → 1045686 (4.14x, limit 5.00x) |
| scale | impl-methods fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 34000 → 136000 (4.00x, limit 5.00x) |
| scale | impl-methods build | 4.06x | ≤ 5x | PASS | hashes 801176 → 3249437 (4.06x, limit 5.00x) |
| scale | traits-of-one-struct check | 4.05x | ≤ 5x | PASS | hashes 605889 → 2456292 (4.05x, limit 5.00x) |
| scale | traits-of-one-struct fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 58500 → 234000 (4.00x, limit 5.00x) |
| scale | traits-of-one-struct build | 4.06x | ≤ 5x | PASS | hashes 1219770 → 4946628 (4.06x, limit 5.00x) |
| scale | impls-of-one-trait check | 4.06x | ≤ 5x | PASS | hashes 532488 → 2163019 (4.06x, limit 5.00x) |
| scale | impls-of-one-trait fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 58500 → 234000 (4.00x, limit 5.00x) |
| scale | impls-of-one-trait build | 4.03x | ≤ 5x | PASS | hashes 1554065 → 6260248 (4.03x, limit 5.00x) |
| scale | operator-impls check | 4.04x | ≤ 5x | PASS | hashes 673689 → 2724545 (4.04x, limit 5.00x) |
| scale | operator-impls fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 92000 → 368000 (4.00x, limit 5.00x) |
| scale | operator-impls build | 4.03x | ≤ 5x | PASS | hashes 1607555 → 6474642 (4.03x, limit 5.00x) |
| scale | derive-items check | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | derive-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 82000 → 328000 (4.00x, limit 5.00x) |
| scale | derive-items build | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | dyn-values check | 4.04x | ≤ 5x | PASS | hashes 782285 → 3162289 (4.04x, limit 5.00x) |
| scale | dyn-values fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 62000 → 248000 (4.00x, limit 5.00x) |
| scale | dyn-values build | 4.00x | ≤ 5x | PASS | scope_probes 15500 → 62000 (4.00x, limit 5.00x) |
| scale | consts check | 4.19x | ≤ 5x | PASS | hashes 44952 → 188563 (4.19x, limit 5.00x) |
| scale | consts fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | consts build | 4.03x | ≤ 5x | PASS | hashes 264436 → 1065170 (4.03x, limit 5.00x) |
| scale | local-items check | 4.06x | ≤ 5x | PASS | hashes 518570 → 2106334 (4.06x, limit 5.00x) |
| scale | local-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 79500 → 318000 (4.00x, limit 5.00x) |
| scale | local-items build | 4.03x | ≤ 5x | PASS | hashes 1447599 → 5834480 (4.03x, limit 5.00x) |
| scale | syntax-items check | 4.01x | ≤ 5x | PASS | held_types 2394 → 9594 (4.01x, limit 5.00x) |
| scale | syntax-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 321000 → 1284000 (4.00x, limit 5.00x) |
| scale | syntax-items build | 4.01x | ≤ 5x | PASS | held_types 2394 → 9594 (4.01x, limit 5.00x) |
| scale | struct-chain check | 4.16x | ≤ 5x | PASS | hashes 123849 → 515369 (4.16x, limit 5.00x) |
| scale | struct-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 21000 → 84000 (4.00x, limit 5.00x) |
| scale | struct-chain-values check | 4.09x | ≤ 5x | PASS | hashes 99857 → 408891 (4.09x, limit 5.00x) |
| scale | struct-chain-values fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | struct-chain-values build | 4.00x | ≤ 5x | PASS | scope_probes 4900 → 19600 (4.00x, limit 5.00x) |
| scale | modules check | 4.02x | ≤ 5x | PASS | hashes 829984 → 3333915 (4.02x, limit 5.00x) |
| scale | modules fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 36000 → 144000 (4.00x, limit 5.00x) |
| scale | modules build | 4.02x | ≤ 5x | PASS | hashes 1210391 → 4867791 (4.02x, limit 5.00x) |
| scale | use-names check | 4.10x | ≤ 5x | PASS | hashes 178049 → 729258 (4.10x, limit 5.00x) |
| scale | use-names fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 36000 → 144000 (4.00x, limit 5.00x) |
| scale | use-names build | 4.05x | ≤ 5x | PASS | hashes 551554 → 2231474 (4.05x, limit 5.00x) |
| scale | generic-fns check | 4.08x | ≤ 5x | PASS | hashes 256396 → 1044857 (4.08x, limit 5.00x) |
| scale | generic-fns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 41500 → 166000 (4.00x, limit 5.00x) |
| scale | generic-fns build | 4.03x | ≤ 5x | PASS | hashes 935776 → 3771145 (4.03x, limit 5.00x) |
| scale | generic-params check | 4.00x | ≤ 5x | PASS | scope_probes 600 → 2400 (4.00x, limit 5.00x) |
| scale | generic-params fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 1800 → 7200 (4.00x, limit 5.00x) |
| scale | generic-params build | 4.05x | ≤ 5x | PASS | hashes 21989 → 89010 (4.05x, limit 5.00x) |
| scale | param-bounds check | 4.09x | ≤ 5x | PASS | hashes 45384 → 185443 (4.09x, limit 5.00x) |
| scale | param-bounds fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 7100 → 28400 (4.00x, limit 5.00x) |
| scale | param-bounds build | 4.05x | ≤ 5x | PASS | hashes 56836 → 230461 (4.05x, limit 5.00x) |
| scale | type-defaults check | 4.01x | ≤ 5x | PASS | hashes 1023378 → 4103412 (4.01x, limit 5.00x) |
| scale | type-defaults fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 118000 → 472000 (4.00x, limit 5.00x) |
| scale | type-defaults build | 4.02x | ≤ 5x | PASS | hashes 2063279 → 8286042 (4.02x, limit 5.00x) |
| scale | alias-chain check | 4.00x | ≤ 5x | PASS | type_nodes 3399 → 13599 (4.00x, limit 5.00x) |
| scale | alias-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 9200 → 36800 (4.00x, limit 5.00x) |
| scale | alias-chain build | 4.00x | ≤ 5x | PASS | type_nodes 3399 → 13599 (4.00x, limit 5.00x) |
| scale | row-chain check | 4.09x | ≤ 5x | PASS | hashes 197667 → 808443 (4.09x, limit 5.00x) |
| scale | row-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 35000 → 140000 (4.00x, limit 5.00x) |
| scale | row-chain build | 4.04x | ≤ 5x | PASS | hashes 596100 → 2410732 (4.04x, limit 5.00x) |
| scale | row-traits check | 4.00x | ≤ 5x | PASS | scope_probes 2200 → 8800 (4.00x, limit 5.00x) |
| scale | row-traits fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 7400 → 29600 (4.00x, limit 5.00x) |
| scale | row-traits build | 4.00x | ≤ 5x | PASS | scope_probes 2200 → 8800 (4.00x, limit 5.00x) |
| scale | closures check | 4.04x | ≤ 5x | PASS | hashes 168790 → 681517 (4.04x, limit 5.00x) |
| scale | closures fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 28000 → 112000 (4.00x, limit 5.00x) |
| scale | closures build | 4.01x | ≤ 5x | PASS | hashes 889874 → 3569613 (4.01x, limit 5.00x) |
| scale | generic-local-fns check | 4.10x | ≤ 5x | PASS | hashes 205961 → 845152 (4.10x, limit 5.00x) |
| scale | generic-local-fns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 42000 → 168000 (4.00x, limit 5.00x) |
| scale | generic-local-fns build | 4.02x | ≤ 5x | PASS | hashes 1152191 → 4636112 (4.02x, limit 5.00x) |
| scale | let-statements check | 4.11x | ≤ 5x | PASS | hashes 32965 → 135444 (4.11x, limit 5.00x) |
| scale | let-statements fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 20000 → 80000 (4.00x, limit 5.00x) |
| scale | let-statements build | 4.10x | ≤ 5x | PASS | hashes 286882 → 1175109 (4.10x, limit 5.00x) |
| scale | matches check | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | matches fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 47000 → 188000 (4.00x, limit 5.00x) |
| scale | matches build | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | enum-arms check | 4.25x | ≤ 5x | PASS | hashes 54145 → 230022 (4.25x, limit 5.00x) |
| scale | enum-arms fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 22500 → 90000 (4.00x, limit 5.00x) |
| scale | enum-arms build | 4.05x | ≤ 5x | PASS | hashes 222764 → 901786 (4.05x, limit 5.00x) |
| scale | tuple-patterns check | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | tuple-patterns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 27500 → 110000 (4.00x, limit 5.00x) |
| scale | tuple-patterns build | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | range-patterns check | 4.08x | ≤ 5x | PASS | hashes 230526 → 940840 (4.08x, limit 5.00x) |
| scale | range-patterns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 59000 → 236000 (4.00x, limit 5.00x) |
| scale | range-patterns build | 4.03x | ≤ 5x | PASS | hashes 950701 → 3829604 (4.03x, limit 5.00x) |
| scale | wide-struct check | 4.13x | ≤ 5x | PASS | hashes 45330 → 187357 (4.13x, limit 5.00x) |
| scale | wide-struct fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 27000 → 108000 (4.00x, limit 5.00x) |
| scale | wide-struct build | 4.02x | ≤ 5x | PASS | hashes 279237 → 1121456 (4.02x, limit 5.00x) |
| scale | call-args check | 4.00x | ≤ 5x | PASS | type_nodes 400 → 1600 (4.00x, limit 5.00x) |
| scale | call-args fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 400 → 1600 (4.00x, limit 5.00x) |
| scale | call-args build | 4.00x | ≤ 5x | PASS | lexed_bytes 400 → 1600 (4.00x, limit 5.00x) |
| scale | binary-chain check | 4.00x | ≤ 5x | PASS | lexed_bytes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | binary-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | binary-chain build | 4.01x | ≤ 5x | PASS | hashes 38293 → 153426 (4.01x, limit 5.00x) |
| scale | interpolation check | 4.00x | ≤ 5x | PASS | lexed_bytes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | interpolation fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | interpolation build | 4.07x | ≤ 5x | PASS | hashes 916783 → 3727127 (4.07x, limit 5.00x) |
| scale | list-literal check | 4.00x | ≤ 5x | PASS | hashes 69371 → 277502 (4.00x, limit 5.00x) |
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
| scale | list-type-nest check | 4.11x | ≤ 5x | PASS | hashes 6000 → 24640 (4.11x, limit 5.00x) |
| scale | list-type-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | list-type-nest build | 4.66x | ≤ 5x | PASS | hashes 435077 → 2029445 (4.66x, limit 5.00x) |
| scale | generic-nest check | 4.30x | ≤ 5x | PASS | hashes 1160 → 4985 (4.30x, limit 5.00x) |
| scale | generic-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-nest build | 4.80x | ≤ 5x | PASS | hashes 6417 → 30773 (4.80x, limit 5.00x) |
| scale | paren-nest check | 3.63x | ≤ 5x | PASS | allocs 387 → 1405 (3.63x, limit 5.00x) |
| scale | paren-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | paren-nest build | 3.77x | ≤ 5x | PASS | hashes 1262 → 4759 (3.77x, limit 5.00x) |
| scale | arith-nest check | 4.00x | ≤ 5x | PASS | hashes 420 → 1678 (4.00x, limit 5.00x) |
| scale | arith-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | arith-nest build | 4.69x | ≤ 5x | PASS | hashes 6513 → 30547 (4.69x, limit 5.00x) |
| scale | bool-nest check | 3.95x | ≤ 5x | PASS | hashes 377 → 1489 (3.95x, limit 5.00x) |
| scale | bool-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | bool-nest build | 4.30x | ≤ 5x | PASS | hashes 3877 → 16655 (4.30x, limit 5.00x) |
| scale | bit-nest check | 4.00x | ≤ 5x | PASS | lexed_bytes 512 → 2048 (4.00x, limit 5.00x) |
| scale | bit-nest fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 512 → 2048 (4.00x, limit 5.00x) |
| scale | bit-nest build | 4.16x | ≤ 5x | PASS | hashes 11643 → 48397 (4.16x, limit 5.00x) |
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
| scale | call-nest build | 3.14x | ≤ 5x | PASS | hashes 4217 → 13254 (3.14x, limit 5.00x) |
| scale | index-nest check | 4.01x | ≤ 5x | PASS | hashes 3971 → 15906 (4.01x, limit 5.00x) |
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
| fmt | hd fmt, 10k lines | 19 ms | ≤ 200 ms | PASS | Timing change ≤10%: noise. |
| fmt | second hd fmt changes nothing | no change | idempotent | PASS |  |
| check-cost | checked run time / unchecked run time | 2.23x | ≤ 1.30x | FAIL | median of 7 interleaved paired ratios; checked 223 ms, unchecked 100 ms |
| dev-speed | geomean dev / optimized | 2.26x | ≤ 4.00x | PASS | fib 0.99x, sum 2.95x, string-build 3.16x, map 3.23x, sort 1.96x |
| dev-speed | worst case dev / optimized | 3.23x | ≤ 10.00x | PASS | map |

## Pillar 2

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| resources | warm check, 10k lines: CPU time | 0.0 ms | ≤ 200 ms | PASS |  |
| resources | warm check, 10k lines: peak RSS | 26.5 MB | ≤ 50.0 MB | PASS |  |
| resources | check, small, cold | 0.13 CPU-s, 98.2 MB | completes ≤ 30 s | PASS | wall 84 ms |
| resources | check, small, warm | 0.00 CPU-s, 24.5 MB | completes ≤ 30 s | PASS | wall 5.0 ms |
| resources | test, small, cold | 0.86 CPU-s, 198.8 MB | completes ≤ 30 s | PASS | wall 465 ms |
| resources | test, small, warm | 0.00 CPU-s, 44.7 MB | completes ≤ 30 s | PASS | wall 13 ms |
| resources | build, small, cold | 0.77 CPU-s, 178.6 MB | completes ≤ 30 s | PASS | wall 421 ms |
| resources | build, small, warm | 0.00 CPU-s, 26.3 MB | completes ≤ 30 s | PASS | wall 6.0 ms |
| resources | check, 10k, cold | 0.30 CPU-s, 126.2 MB | completes ≤ 30 s | PASS | wall 177 ms |
| resources | check, 10k, warm | 0.00 CPU-s, 26.5 MB | completes ≤ 30 s | PASS | wall 6.0 ms |
| resources | test, 10k, cold | 1.36 CPU-s, 256.4 MB | completes ≤ 30 s | PASS | wall 787 ms |
| resources | test, 10k, warm | 0.03 CPU-s, 64.6 MB | completes ≤ 30 s | PASS | wall 32 ms |
| resources | build, 10k, cold | 0.75 CPU-s, 186.9 MB | completes ≤ 30 s | PASS | wall 414 ms |
| resources | build, 10k, warm | 0.00 CPU-s, 26.6 MB | completes ≤ 30 s | PASS | wall 6.0 ms |
| resources | check, 50k, cold | 1.01 CPU-s, 289.4 MB | completes ≤ 150 s | PASS | wall 544 ms |
| resources | check, 50k, warm | 0.00 CPU-s, 30.2 MB | completes ≤ 150 s | PASS | wall 9.0 ms |
| resources | test, 50k, cold | 3.51 CPU-s, 532.8 MB | completes ≤ 150 s | PASS | wall 2110 ms |
| resources | test, 50k, warm | 0.14 CPU-s, 115.2 MB | completes ≤ 150 s | PASS | wall 94 ms |
| resources | build, 50k, cold | 0.78 CPU-s, 196.4 MB | completes ≤ 150 s | PASS | wall 431 ms |
| resources | build, 50k, warm | 0.00 CPU-s, 32.7 MB | completes ≤ 150 s | PASS | wall 9.0 ms |
| long-session | RSS growth, REPL inputs 100 to 1000 | 29.4 MB | ≤ 22.0 MB | FAIL | RSS 125.7 MB at input 100, 135.5 MB at input 1000; build per input 84 ms at 50, 77 ms at 1000; 4 KiB pages |
| startup | hd --version: wall time | 2.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: peak RSS | 9.9 MB | ≤ 10.0 MB | PASS |  |
| startup | hd check empty.hd, just written: wall time | 4.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: peak RSS | 17.3 MB | ≤ 10.0 MB | FAIL |  |
| startup | hd check empty.hd, settled: wall time | 4.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: peak RSS | 17.2 MB | ≤ 10.0 MB | FAIL |  |
| concurrency | script | - | completes | FAIL | metric worker ended before replying |
| disk | artifacts per worktree | 0.0 MB | ≤ 10.0 MB | PASS | 10 files; HD_CACHE 21.9 MB, shared per user, not counted |
| disk | toolchain, once per machine | 38.2 MB | recorded, no target | PASS | toolchain files: /home/runner/work/hd-lang/hd-lang/target/dist/hd |
| parallel-speedup | speedup, 50k lines, 4 threads vs 1 | 2.21x | ≥ 2.40x | FAIL | by --jobs |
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
| proptest-perf | property cases per second | 128k/s | ≥ 100k/s | PASS | 6000 extra cases took 47 ms; hd test, median of 3 |
| proptest-perf | time to shrink a known failure | 2.0 ms | ≤ 1000 ms | PASS | shrink=500 minus shrink=0, median of 3 |
| unit-test-perf | 1,000 unit tests, warm | 38 ms | ≤ 1000 ms | PASS | the run reports 1000 of 1000 passed |
| unit-test-perf | overhead per unit test | 0.0 ms | ≤ 1.0 ms | PASS | 100 tests: 15 ms |
| integration-test-perf | setup per integration test program | 1.1 ms | ≤ 20 ms | PASS | 10 programs: 28 ms for 21 tests, 1.3 ms per test |
| integration-test-perf | total time growth in programs | 0.399 | exponent &lt; 1 (sublinear) | PASS | beyond the 0-program run: 10 ms at 2, 19 ms at 10 programs |
| integration-test-perf | cost per doc test | 3.4 ms | ≤ 20 ms | PASS | 10 doc tests: 42 ms; the run reports 11 of 11 passed |
| runtime | geomean hd / Node | 0.19x | ≤ 1.50x | PASS | 5 cases |
| runtime | fib: hd / Node | 0.43x | ≤ 3.00x | PASS | hd 2.1 ms (p10 2.1, p90 2.1), Node 4.9 ms; release build, run as hd FILE.cwasm |
| runtime | sum: hd / Node | 0.06x | ≤ 3.00x | PASS | hd 2.2 ms (p10 2.2, p90 2.2), Node 36 ms; release build, run as hd FILE.cwasm |
| runtime | string-build: hd / Node | 0.14x | ≤ 3.00x | PASS | hd 0.5 ms (p10 0.5, p90 0.5), Node 3.5 ms; release build, run as hd FILE.cwasm |
| runtime | map: hd / Node | 0.33x | ≤ 3.00x | PASS | hd 1.5 ms (p10 1.5, p90 2.1), Node 4.5 ms; release build, run as hd FILE.cwasm |
| runtime | sort: hd / Node | 0.22x | ≤ 3.00x | PASS | hd 3.2 ms (p10 3.2, p90 3.3), Node 15 ms; release build, run as hd FILE.cwasm |
| allocations | counted loop, bytes per iteration | 0.00 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | list loop, bytes per iteration | 0.00 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | map loop, bytes per iteration | 0.00 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | iterator chain, bytes per iteration | 0.00 B/iter | ≤ 1 allocation (≤ 32 B/iter) | PASS | release build, run as hd FILE.wasm |
| size-startup-heap | tiny program, release Wasm size | 4869 B | ≤ 2048 B | FAIL | benchmarks: fib 4720 B, sum 4550 B, string-build 7518 B, map 7923 B, sort 12093 B |
| size-startup-heap | tiny program, start to first output | 2.0 ms | ≤ 5.0 ms | PASS | release build, run as hd FILE.cwasm |
| size-startup-heap | peak heap, map: hd / Node | 0.55x | ≤ 2.00x | PASS | hd +7.8 MB, Node +14.3 MB over an empty program |
| size-startup-heap | peak heap, string-build: hd / Node | 0.14x | ≤ 2.00x | PASS | hd +2.8 MB, Node +20.1 MB over an empty program |
| host-call-overhead | Console println, per call | 2.3 µs | ≤ 1.0 µs | FAIL | 100000 calls; release build, run as hd FILE.cwasm |
| host-call-overhead | Fs read_text!, per call | 7.7 µs | ≤ 10 µs | PASS | 10000 calls; release build, run as hd FILE.cwasm |
| host-call-overhead | serde boundary (list_dir!), per call | 14 µs | ≤ 5.0 µs | FAIL | 10000 calls; release build, run as hd FILE.cwasm |
| suspension-overhead | await of a ready value, per await | 0.00 ns | ≤ 100 ns | PASS | 0.00 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | all! of two ready tasks, throughput | 21.1M/s | ≥ 1.0M/s | PASS | 95 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | race! of two ready tasks, throughput | 14.3M/s | ≥ 1.0M/s | PASS | 140 ns per iteration; release build, run as hd FILE.cwasm |
| serde-throughput | JSON encode, hd / Node MB/s | 0.42x | ≥ 0.50x | FAIL | median of 7 interleaved paired ratios; hd 370 MB/s (45488 B document), Node 872 MB/s; HD work 352 ms over 3000 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| serde-throughput | JSON decode, hd / Node MB/s | 0.49x | ≥ 0.50x | FAIL | median of 7 interleaved paired ratios; hd 167 MB/s (45488 B document), Node 343 MB/s; HD work 490 ms over 1890 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | string build, hd / Node MB/s | 7.51x | ≥ 0.50x | PASS | median of 7 interleaved paired ratios; hd 2106 MB/s (1088890 B document), Node 282 MB/s; HD work 355 ms over 720 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | split, hd / Node MB/s | 1.63x | ≥ 0.50x | PASS | median of 7 interleaved paired ratios; hd 942 MB/s (1088890 B document), Node 588 MB/s; HD work 507 ms over 460 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | regex find_all, hd / Node MB/s | 0.91x | ≥ 0.50x | PASS | median of 7 interleaved paired ratios; hd 174 MB/s (1088890 B document), Node 192 MB/s; HD work 389 ms over 65 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| dead-code | Wasm bytes per 1,000 lines | 8429 B | ≤ 10240 B | PASS | 15836 B at 1075 lines, 91705 B at 10076 lines; release build, run as hd FILE.wasm |
| dead-code | no unused std in the program | none | none | PASS | 908 B either way; checked sizes, and import and export names |
| long-run-memory | RSS growth after warm-up, 1 min | 0.0 MB | ≤ 10.0 MB | PASS | 36358000 requests; RSS 25.7 MB after warm-up, 25.7 MB at the end; release build, run as hd FILE.cwasm |

## Correctness gate

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| conformance | pass rate, known failures excluded | 100.0% | ≥ 100.0% | PASS | 10142 of 10142 unlisted cases passed |
| conformance | listed known failures | 0 | ≤ 0 | PASS | KNOWN_FAILURES.tsv |
| incremental-soundness | incremental equals clean, after each edit | 100.0% | ≥ 100.0% | PASS | 20 of 20 runs matched over 16 edits |

## Recent runs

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
