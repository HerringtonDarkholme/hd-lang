# Daily goal metrics

Finished: 2026-12-12T13:13:50.553Z. Commit: f654e6df8aea444fc0cd3d9665ec313af7f15a67.
Machine: ubuntu-latest, 4 CPUs (INTEL(R) XEON(R) PLATINUM 8573C).
Compiler: target/dist/hd.

303 passed, 15 failed, 0 n/a.

Timing movements of 10% or less are flagged as noise, not regressions.

## Changed since the previous run

- edit-latency: p50 check after an edit: pass 27 ms → pass 37 ms
- edit-latency: p95 check after an edit: pass 30 ms → pass 42 ms
- cold-check: median cold check, 10k lines: pass 182 ms → pass 225 ms
- test-latency: median edit-then-test: pass 89 ms → pass 118 ms
- pathological: overlapping-from: time at 4x: pass 120 ms → pass 150 ms
- pathological: deep-blocks: time at 4x: pass 105 ms → pass 127 ms
- pathological: deep-parens: time at 4x: pass 108 ms → pass 139 ms
- pathological: method-chain: time at 4x: pass 104 ms → pass 128 ms
- pathological: iterator-chain: time at 4x: pass 113 ms → pass 150 ms
- pathological: wide-list-literal: time at 4x: pass 105 ms → pass 147 ms
- pathological: large-enum-match: time at 4x: pass 99 ms → pass 135 ms
- pathological: deep-generic: time at 4x: pass 110 ms → pass 136 ms
- pathological: question-chain: time at 4x: pass 105 ms → pass 126 ms
- pathological: big-file: time at 4x: pass 161 ms → pass 227 ms
- fmt: hd fmt, 10k lines: pass 29 ms → pass 25 ms
- dev-speed: worst case dev / optimized: pass 3.68x → pass 3.15x
- long-session: RSS growth, REPL inputs 100 to 1000: fail 72.9 MB → fail 30.0 MB
- startup: hd check empty.hd, just written: wall time: pass 4.0 ms → pass 5.0 ms
- startup: hd check empty.hd, settled: wall time: pass 3.0 ms → pass 5.0 ms
- concurrency: p95 latency at N = 4 vs N = 1: pass 1.43x → fail 1.53x
- concurrency: total CPU growth exponent, N = 1 to 16: pass 0.52 → pass 0.58
- proptest-perf: property cases per second: pass 122k/s → fail 94k/s
- proptest-perf: time to shrink a known failure: pass 3.0 ms → pass 0.0 ms
- unit-test-perf: 1,000 unit tests, warm: pass 37 ms → pass 52 ms
- integration-test-perf: setup per integration test program: pass 0.6 ms → pass 1.1 ms
- integration-test-perf: total time growth in programs: pass 0.348 → pass 0.464
- integration-test-perf: cost per doc test: pass 3.9 ms → pass 5.0 ms
- runtime: string-build: hd / Node: pass 0.19x → pass 0.17x
- allocations: list loop, bytes per iteration: pass 0.02 B/iter → pass 0.00 B/iter
- allocations: map loop, bytes per iteration: pass 0.00 B/iter → pass 0.02 B/iter
- size-startup-heap: tiny program, start to first output: pass 2.0 ms → pass 3.0 ms
- host-call-overhead: Console println, per call: fail 1.1 µs → fail 1.8 µs
- host-call-overhead: Fs read_text!, per call: pass 2.9 µs → pass 4.0 µs
- host-call-overhead: serde boundary (list_dir!), per call: fail 6.7 µs → fail 10 µs
- suspension-overhead: all! of two ready tasks, throughput: pass 19.0M/s → pass 16.0M/s
- suspension-overhead: race! of two ready tasks, throughput: pass 12.9M/s → pass 10.0M/s
- serde-throughput: JSON decode, hd / Node MB/s: fail 0.28x → fail 0.25x
- text-throughput: regex find_all, hd / Node MB/s: fail 0.47x → pass 0.56x

## Pillar 1

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| edit-latency | p50 check after an edit | 37 ms | ≤ 50 ms | PASS |  |
| edit-latency | p95 check after an edit | 42 ms | ≤ 200 ms | PASS |  |
| cold-check | median cold check, 10k lines | 225 ms | ≤ 1000 ms | PASS |  |
| test-latency | median edit-then-test | 118 ms | ≤ 300 ms | PASS |  |
| mistakes | programs with exactly one diagnostic | 100.0% | ≥ 95.0% | PASS | 68 of 68 |
| mistakes | one diagnostic with the expected code | 100.0% | ≥ 95.0% | PASS | 68 of 68 |
| mistakes | fix-it makes hd check pass | 54.4% | ≥ 80.0% | FAIL | 37 of 68 resolved; 37 offered a fix-it |
| mistakes | largest diagnostic text (bytes / 4) | 70 tokens | ≤ 60 tokens | FAIL | largest: mut-on-binding-type; median 35 tokens, 139 B; 64 of 68 within |
| mistakes | largest diagnostic JSON (bytes / 4) | 184 tokens | ≤ 60 tokens | FAIL | largest: interpolate-optional, 735 B; median 76 tokens, 303 B; 68 diagnostics |
| answer-size | hd doc of a data type | 153 B | ≤ 1000 B | PASS |  |
| answer-size | one failing hd test, text | 319 B | ≤ 800 B | PASS |  |
| answer-size | one failing test, JSON object | 139 B | ≤ 400 B | PASS |  |
| answer-size | one diagnostic, JSON object | 159 B | ≤ 600 B | PASS |  |
| determinism | inputs with byte-identical output | 8 of 8 | all identical | PASS |  |
| pathological | overlapping-from: time at 4x | 150 ms | ≤ 2000 ms | PASS |  |
| pathological | overlapping-from: peak RSS at 4x | 95.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | overlapping-from: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 142.0 → 150.0 ms, start-up 132.0 ms |
| pathological | deep-blocks: time at 4x | 127 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-blocks: peak RSS at 4x | 89.8 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-blocks: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 129.0 → 127.0 ms, start-up 132.0 ms |
| pathological | deep-parens: time at 4x | 139 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-parens: peak RSS at 4x | 87.5 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-parens: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 137.0 → 139.0 ms, start-up 132.0 ms |
| pathological | method-chain: time at 4x | 128 ms | ≤ 2000 ms | PASS |  |
| pathological | method-chain: peak RSS at 4x | 92.6 MB | ≤ 200.0 MB | PASS |  |
| pathological | method-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 127.0 → 128.0 ms, start-up 132.0 ms |
| pathological | iterator-chain: time at 4x | 150 ms | ≤ 2000 ms | PASS |  |
| pathological | iterator-chain: peak RSS at 4x | 89.0 MB | ≤ 200.0 MB | PASS |  |
| pathological | iterator-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 132.0 → 150.0 ms, start-up 132.0 ms |
| pathological | wide-list-literal: time at 4x | 147 ms | ≤ 2000 ms | PASS |  |
| pathological | wide-list-literal: peak RSS at 4x | 95.4 MB | ≤ 200.0 MB | PASS |  |
| pathological | wide-list-literal: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 195.0 → 147.0 ms, start-up 132.0 ms |
| pathological | large-enum-match: time at 4x | 135 ms | ≤ 2000 ms | PASS |  |
| pathological | large-enum-match: peak RSS at 4x | 94.3 MB | ≤ 200.0 MB | PASS |  |
| pathological | large-enum-match: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 132.0 → 135.0 ms, start-up 132.0 ms |
| pathological | deep-generic: time at 4x | 136 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-generic: peak RSS at 4x | 87.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-generic: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 137.0 → 136.0 ms, start-up 132.0 ms |
| pathological | question-chain: time at 4x | 126 ms | ≤ 2000 ms | PASS |  |
| pathological | question-chain: peak RSS at 4x | 94.8 MB | ≤ 200.0 MB | PASS |  |
| pathological | question-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 132.0 → 126.0 ms, start-up 132.0 ms |
| pathological | big-file: time at 4x | 227 ms | ≤ 2000 ms | PASS |  |
| pathological | big-file: peak RSS at 4x | 131.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | big-file: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 168.0 → 227.0 ms, start-up 132.0 ms |
| scale | fn-items check | 4.10x | ≤ 5x | PASS | hashes 167310 → 686785 (4.10x, limit 5.00x) |
| scale | fn-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 24500 → 98000 (4.00x, limit 5.00x) |
| scale | fn-items build | 4.05x | ≤ 5x | PASS | hashes 529999 → 2144858 (4.05x, limit 5.00x) |
| scale | bang-chain check | 4.10x | ≤ 5x | PASS | hashes 162008 → 664675 (4.10x, limit 5.00x) |
| scale | bang-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 20500 → 82000 (4.00x, limit 5.00x) |
| scale | bang-chain build | 4.05x | ≤ 5x | PASS | hashes 495000 → 2004680 (4.05x, limit 5.00x) |
| scale | struct-items check | 4.09x | ≤ 5x | PASS | hashes 166890 → 683237 (4.09x, limit 5.00x) |
| scale | struct-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 48000 → 192000 (4.00x, limit 5.00x) |
| scale | struct-items build | 4.02x | ≤ 5x | PASS | hashes 703904 → 2831097 (4.02x, limit 5.00x) |
| scale | enum-items check | 4.07x | ≤ 5x | PASS | hashes 447220 → 1821238 (4.07x, limit 5.00x) |
| scale | enum-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 94000 → 376000 (4.00x, limit 5.00x) |
| scale | enum-items build | 4.03x | ≤ 5x | PASS | hashes 1459485 → 5877079 (4.03x, limit 5.00x) |
| scale | trait-items check | 4.03x | ≤ 5x | PASS | hashes 826649 → 3328856 (4.03x, limit 5.00x) |
| scale | trait-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 90000 → 360000 (4.00x, limit 5.00x) |
| scale | trait-items build | 4.04x | ≤ 5x | PASS | hashes 1774219 → 7163991 (4.04x, limit 5.00x) |
| scale | impl-methods check | 4.14x | ≤ 5x | PASS | hashes 237144 → 982473 (4.14x, limit 5.00x) |
| scale | impl-methods fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 34000 → 136000 (4.00x, limit 5.00x) |
| scale | impl-methods build | 4.05x | ≤ 5x | PASS | hashes 773007 → 3133612 (4.05x, limit 5.00x) |
| scale | traits-of-one-struct check | 4.05x | ≤ 5x | PASS | hashes 593547 → 2404948 (4.05x, limit 5.00x) |
| scale | traits-of-one-struct fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 58500 → 234000 (4.00x, limit 5.00x) |
| scale | traits-of-one-struct build | 4.05x | ≤ 5x | PASS | hashes 1195244 → 4845969 (4.05x, limit 5.00x) |
| scale | impls-of-one-trait check | 4.06x | ≤ 5x | PASS | hashes 521440 → 2117882 (4.06x, limit 5.00x) |
| scale | impls-of-one-trait fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 58500 → 234000 (4.00x, limit 5.00x) |
| scale | impls-of-one-trait build | 4.03x | ≤ 5x | PASS | hashes 1511889 → 6087496 (4.03x, limit 5.00x) |
| scale | operator-impls check | 4.05x | ≤ 5x | PASS | hashes 653395 → 2643573 (4.05x, limit 5.00x) |
| scale | operator-impls fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 92000 → 368000 (4.00x, limit 5.00x) |
| scale | operator-impls build | 4.03x | ≤ 5x | PASS | hashes 1564986 → 6301627 (4.03x, limit 5.00x) |
| scale | derive-items check | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | derive-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 82000 → 328000 (4.00x, limit 5.00x) |
| scale | derive-items build | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | dyn-values check | 4.05x | ≤ 5x | PASS | hashes 714992 → 2895117 (4.05x, limit 5.00x) |
| scale | dyn-values fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 62000 → 248000 (4.00x, limit 5.00x) |
| scale | dyn-values build | 4.02x | ≤ 5x | PASS | hashes 2328424 → 9355111 (4.02x, limit 5.00x) |
| scale | consts check | 4.20x | ≤ 5x | PASS | hashes 44676 → 187638 (4.20x, limit 5.00x) |
| scale | consts fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | consts build | 4.03x | ≤ 5x | PASS | hashes 286700 → 1154576 (4.03x, limit 5.00x) |
| scale | local-items check | 4.06x | ≤ 5x | PASS | hashes 498698 → 2026683 (4.06x, limit 5.00x) |
| scale | local-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 79500 → 318000 (4.00x, limit 5.00x) |
| scale | local-items build | 4.03x | ≤ 5x | PASS | hashes 1388924 → 5596291 (4.03x, limit 5.00x) |
| scale | syntax-items check | 4.00x | ≤ 5x | PASS | item_body_checks 1900 → 7600 (4.00x, limit 5.00x) |
| scale | syntax-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 319800 → 1279200 (4.00x, limit 5.00x) |
| scale | syntax-items build | 4.00x | ≤ 5x | PASS | item_body_checks 1900 → 7600 (4.00x, limit 5.00x) |
| scale | struct-chain check | 4.16x | ≤ 5x | PASS | hashes 123857 → 515611 (4.16x, limit 5.00x) |
| scale | struct-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 21000 → 84000 (4.00x, limit 5.00x) |
| scale | struct-chain-values check | 4.09x | ≤ 5x | PASS | hashes 98572 → 403604 (4.09x, limit 5.00x) |
| scale | struct-chain-values fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | struct-chain-values build | 4.00x | ≤ 5x | PASS | scope_probes 4900 → 19600 (4.00x, limit 5.00x) |
| scale | modules check | 4.02x | ≤ 5x | PASS | hashes 827444 → 3324226 (4.02x, limit 5.00x) |
| scale | modules fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 36000 → 144000 (4.00x, limit 5.00x) |
| scale | modules build | 4.02x | ≤ 5x | PASS | hashes 1197590 → 4815542 (4.02x, limit 5.00x) |
| scale | use-names check | 4.10x | ≤ 5x | PASS | hashes 175780 → 719834 (4.10x, limit 5.00x) |
| scale | use-names fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 36000 → 144000 (4.00x, limit 5.00x) |
| scale | use-names build | 4.04x | ≤ 5x | PASS | hashes 539291 → 2179118 (4.04x, limit 5.00x) |
| scale | generic-fns check | 4.07x | ≤ 5x | PASS | hashes 253250 → 1031206 (4.07x, limit 5.00x) |
| scale | generic-fns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 41500 → 166000 (4.00x, limit 5.00x) |
| scale | generic-fns build | 4.03x | ≤ 5x | PASS | hashes 915617 → 3686604 (4.03x, limit 5.00x) |
| scale | generic-params check | 4.14x | ≤ 5x | PASS | hashes 12073 → 49948 (4.14x, limit 5.00x) |
| scale | generic-params fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 2500 → 10000 (4.00x, limit 5.00x) |
| scale | generic-params build | 4.07x | ≤ 5x | PASS | hashes 20385 → 83023 (4.07x, limit 5.00x) |
| scale | param-bounds check | 4.06x | ≤ 5x | PASS | hashes 44368 → 180167 (4.06x, limit 5.00x) |
| scale | param-bounds fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 7100 → 28400 (4.00x, limit 5.00x) |
| scale | param-bounds build | 4.04x | ≤ 5x | PASS | hashes 55699 → 225227 (4.04x, limit 5.00x) |
| scale | type-defaults check | 4.01x | ≤ 5x | PASS | hashes 998283 → 4001785 (4.01x, limit 5.00x) |
| scale | type-defaults fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 118000 → 472000 (4.00x, limit 5.00x) |
| scale | type-defaults build | 4.02x | ≤ 5x | PASS | hashes 2073163 → 8334795 (4.02x, limit 5.00x) |
| scale | alias-chain check | 4.00x | ≤ 5x | PASS | type_nodes 3399 → 13599 (4.00x, limit 5.00x) |
| scale | alias-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 9200 → 36800 (4.00x, limit 5.00x) |
| scale | alias-chain build | 4.00x | ≤ 5x | PASS | type_nodes 3399 → 13599 (4.00x, limit 5.00x) |
| scale | row-chain check | 4.09x | ≤ 5x | PASS | hashes 190288 → 778898 (4.09x, limit 5.00x) |
| scale | row-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 35000 → 140000 (4.00x, limit 5.00x) |
| scale | row-chain build | 4.04x | ≤ 5x | PASS | hashes 577616 → 2334102 (4.04x, limit 5.00x) |
| scale | row-traits check | 4.00x | ≤ 5x | PASS | scope_probes 2200 → 8800 (4.00x, limit 5.00x) |
| scale | row-traits fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 7400 → 29600 (4.00x, limit 5.00x) |
| scale | row-traits build | 4.00x | ≤ 5x | PASS | scope_probes 2200 → 8800 (4.00x, limit 5.00x) |
| scale | closures check | 4.04x | ≤ 5x | PASS | hashes 156278 → 631728 (4.04x, limit 5.00x) |
| scale | closures fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 28000 → 112000 (4.00x, limit 5.00x) |
| scale | closures build | 4.01x | ≤ 5x | PASS | hashes 856850 → 3437558 (4.01x, limit 5.00x) |
| scale | generic-local-fns check | 4.11x | ≤ 5x | PASS | hashes 194800 → 800312 (4.11x, limit 5.00x) |
| scale | generic-local-fns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 42000 → 168000 (4.00x, limit 5.00x) |
| scale | generic-local-fns build | 4.02x | ≤ 5x | PASS | hashes 1116685 → 4493853 (4.02x, limit 5.00x) |
| scale | let-statements check | 4.08x | ≤ 5x | PASS | hashes 33303 → 135899 (4.08x, limit 5.00x) |
| scale | let-statements fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 20000 → 80000 (4.00x, limit 5.00x) |
| scale | let-statements build | 4.09x | ≤ 5x | PASS | hashes 285727 → 1169574 (4.09x, limit 5.00x) |
| scale | matches check | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | matches fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 47000 → 188000 (4.00x, limit 5.00x) |
| scale | matches build | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | enum-arms check | 4.27x | ≤ 5x | PASS | hashes 51050 → 218049 (4.27x, limit 5.00x) |
| scale | enum-arms fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 22500 → 90000 (4.00x, limit 5.00x) |
| scale | enum-arms build | 4.05x | ≤ 5x | PASS | hashes 217546 → 882027 (4.05x, limit 5.00x) |
| scale | tuple-patterns check | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | tuple-patterns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 27500 → 110000 (4.00x, limit 5.00x) |
| scale | tuple-patterns build | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | range-patterns check | 4.08x | ≤ 5x | PASS | hashes 226539 → 925303 (4.08x, limit 5.00x) |
| scale | range-patterns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 59000 → 236000 (4.00x, limit 5.00x) |
| scale | range-patterns build | 4.03x | ≤ 5x | PASS | hashes 924143 → 3720810 (4.03x, limit 5.00x) |
| scale | wide-struct check | 4.14x | ≤ 5x | PASS | hashes 39672 → 164247 (4.14x, limit 5.00x) |
| scale | wide-struct fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 27000 → 108000 (4.00x, limit 5.00x) |
| scale | wide-struct build | 4.02x | ≤ 5x | PASS | hashes 268628 → 1078692 (4.02x, limit 5.00x) |
| scale | call-args check | 4.23x | ≤ 5x | PASS | hashes 4157 → 17576 (4.23x, limit 5.00x) |
| scale | call-args fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 2400 → 9600 (4.00x, limit 5.00x) |
| scale | call-args build | 4.06x | ≤ 5x | PASS | hashes 23027 → 93397 (4.06x, limit 5.00x) |
| scale | binary-chain check | 4.00x | ≤ 5x | PASS | lexed_bytes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | binary-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | binary-chain build | 4.01x | ≤ 5x | PASS | hashes 37283 → 149434 (4.01x, limit 5.00x) |
| scale | interpolation check | 4.00x | ≤ 5x | PASS | lexed_bytes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | interpolation fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | interpolation build | 4.07x | ≤ 5x | PASS | hashes 892207 → 3629061 (4.07x, limit 5.00x) |
| scale | list-literal check | 4.00x | ≤ 5x | PASS | join_work 500 → 2000 (4.00x, limit 5.00x) |
| scale | list-literal fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 6000 → 24000 (4.00x, limit 5.00x) |
| scale | list-literal build | 4.08x | ≤ 5x | PASS | hashes 61126 → 249286 (4.08x, limit 5.00x) |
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
| scale | option-nest build | 4.00x | ≤ 5x | PASS | hashes 13169 → 52677 (4.00x, limit 5.00x) |
| scale | list-type-nest check | 4.18x | ≤ 5x | PASS | hashes 902 → 3774 (4.18x, limit 5.00x) |
| scale | list-type-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | list-type-nest build | 4.17x | ≤ 5x | PASS | hashes 5434 → 22682 (4.17x, limit 5.00x) |
| scale | generic-nest check | 4.30x | ≤ 5x | PASS | hashes 1160 → 4984 (4.30x, limit 5.00x) |
| scale | generic-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-nest build | 4.80x | ≤ 5x | PASS | hashes 6254 → 30034 (4.80x, limit 5.00x) |
| scale | paren-nest check | 3.61x | ≤ 5x | PASS | allocs 371 → 1341 (3.61x, limit 5.00x) |
| scale | paren-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | paren-nest build | 3.77x | ≤ 5x | PASS | hashes 1229 → 4631 (3.77x, limit 5.00x) |
| scale | arith-nest check | 4.01x | ≤ 5x | PASS | hashes 419 → 1679 (4.01x, limit 5.00x) |
| scale | arith-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | arith-nest build | 4.70x | ≤ 5x | PASS | hashes 6441 → 30252 (4.70x, limit 5.00x) |
| scale | bool-nest check | 3.95x | ≤ 5x | PASS | hashes 377 → 1490 (3.95x, limit 5.00x) |
| scale | bool-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | bool-nest build | 4.30x | ≤ 5x | PASS | hashes 3838 → 16493 (4.30x, limit 5.00x) |
| scale | bit-nest check | 4.00x | ≤ 5x | PASS | lexed_bytes 512 → 2048 (4.00x, limit 5.00x) |
| scale | bit-nest fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 512 → 2048 (4.00x, limit 5.00x) |
| scale | bit-nest build | 4.16x | ≤ 5x | PASS | hashes 11563 → 48067 (4.16x, limit 5.00x) |
| scale | tuple-nest check | 4.07x | ≤ 5x | PASS | hashes 1911 → 7779 (4.07x, limit 5.00x) |
| scale | tuple-nest fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 336 → 1344 (4.00x, limit 5.00x) |
| scale | tuple-nest build | 4.01x | ≤ 5x | PASS | hashes 13159 → 52715 (4.01x, limit 5.00x) |
| scale | tuple-nest-string check | 4.04x | ≤ 5x | PASS | hashes 1932 → 7802 (4.04x, limit 5.00x) |
| scale | tuple-nest-string fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 384 → 1536 (4.00x, limit 5.00x) |
| scale | tuple-nest-string build | 4.31x | ≤ 5x | PASS | control 406 → 1750 (4.31x, limit 5.00x) |
| scale | if-expr-nest check | 3.75x | ≤ 5x | PASS | hashes 361 → 1353 (3.75x, limit 5.00x) |
| scale | if-expr-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | if-expr-nest build | 3.88x | ≤ 5x | PASS | use_facts 667 → 2587 (3.88x, limit 5.00x) |
| scale | call-nest check | 3.85x | ≤ 5x | PASS | hashes 522 → 2012 (3.85x, limit 5.00x) |
| scale | call-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | call-nest build | 3.13x | ≤ 5x | PASS | hashes 4192 → 13134 (3.13x, limit 5.00x) |
| scale | index-nest check | - | ≤ 5x | PASS | no counter reached the floor |
| scale | index-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | index-nest build | 3.85x | ≤ 5x | PASS | hashes 3323 → 12791 (3.85x, limit 5.00x) |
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
| diag-location | diagnostics on the mistake's line | 98.5% | ≥ 95.0% | PASS | 67 of 68; misses: operator-line-break@9 |
| fixit-safety | fix-its that add no error | 100.0% | ≥ 100.0% | PASS | 37 of 37 safe |
| fmt | hd fmt, 10k lines | 25 ms | ≤ 200 ms | PASS |  |
| fmt | second hd fmt changes nothing | no change | idempotent | PASS |  |
| check-cost | checked run time / unchecked run time | 2.31x | ≤ 1.30x | FAIL | median of 7 interleaved paired ratios; checked 312 ms, unchecked 135 ms |
| dev-speed | geomean dev / optimized | 1.71x | ≤ 4.00x | PASS | fib 0.98x, sum 2.53x, string-build 3.15x, map 1.22x, sort 1.53x |
| dev-speed | worst case dev / optimized | 3.15x | ≤ 10.00x | PASS | string-build |

## Pillar 2

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| resources | warm check, 10k lines: CPU time | 0.0 ms | ≤ 200 ms | PASS |  |
| resources | warm check, 10k lines: peak RSS | 26.6 MB | ≤ 50.0 MB | PASS |  |
| resources | check, small, cold | 0.18 CPU-s, 92.4 MB | completes ≤ 30 s | PASS | wall 119 ms |
| resources | check, small, warm | 0.00 CPU-s, 26.3 MB | completes ≤ 30 s | PASS | wall 7.0 ms |
| resources | test, small, cold | 1.07 CPU-s, 186.7 MB | completes ≤ 30 s | PASS | wall 577 ms |
| resources | test, small, warm | 0.02 CPU-s, 48.8 MB | completes ≤ 30 s | PASS | wall 19 ms |
| resources | build, small, cold | 0.99 CPU-s, 173.9 MB | completes ≤ 30 s | PASS | wall 536 ms |
| resources | build, small, warm | 0.00 CPU-s, 26.5 MB | completes ≤ 30 s | PASS | wall 7.0 ms |
| resources | check, 10k, cold | 0.42 CPU-s, 128.3 MB | completes ≤ 30 s | PASS | wall 239 ms |
| resources | check, 10k, warm | 0.00 CPU-s, 26.6 MB | completes ≤ 30 s | PASS | wall 8.0 ms |
| resources | test, 10k, cold | 1.52 CPU-s, 230.5 MB | completes ≤ 30 s | PASS | wall 854 ms |
| resources | test, 10k, warm | 0.06 CPU-s, 64.2 MB | completes ≤ 30 s | PASS | wall 42 ms |
| resources | build, 10k, cold | 1.00 CPU-s, 176.7 MB | completes ≤ 30 s | PASS | wall 543 ms |
| resources | build, 10k, warm | 0.00 CPU-s, 26.8 MB | completes ≤ 30 s | PASS | wall 7.0 ms |
| resources | check, 50k, cold | 1.37 CPU-s, 282.9 MB | completes ≤ 150 s | PASS | wall 731 ms |
| resources | check, 50k, warm | 0.01 CPU-s, 32.1 MB | completes ≤ 150 s | PASS | wall 12 ms |
| resources | test, 50k, cold | 3.38 CPU-s, 433.0 MB | completes ≤ 150 s | PASS | wall 1994 ms |
| resources | test, 50k, warm | 0.18 CPU-s, 112.0 MB | completes ≤ 150 s | PASS | wall 114 ms |
| resources | build, 50k, cold | 1.02 CPU-s, 186.3 MB | completes ≤ 150 s | PASS | wall 560 ms |
| resources | build, 50k, warm | 0.01 CPU-s, 32.6 MB | completes ≤ 150 s | PASS | wall 13 ms |
| long-session | RSS growth, REPL inputs 100 to 1000 | 30.0 MB | ≤ 22.0 MB | FAIL | RSS 130.5 MB at input 100, 129.4 MB at input 1000; build per input 100 ms at 50, 90 ms at 1000; 4 KiB pages |
| startup | hd --version: wall time | 3.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: peak RSS | 9.8 MB | ≤ 10.0 MB | PASS |  |
| startup | hd check empty.hd, just written: wall time | 5.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: peak RSS | 17.5 MB | ≤ 10.0 MB | FAIL |  |
| startup | hd check empty.hd, settled: wall time | 5.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: peak RSS | 17.3 MB | ≤ 10.0 MB | FAIL |  |
| concurrency | p95 latency at N = 4 vs N = 1 | 1.53x | ≤ 1.50x | FAIL | p95 129 ms at N = 1; 4 cores; total CPU 360 ms |
| concurrency | p95 latency at N = 16 vs N = 1 | 2.89x | ≤ 6.00x | PASS | p95 129 ms at N = 1; 4 cores; total CPU 1000 ms |
| concurrency | total CPU growth exponent, N = 1 to 16 | 0.58 | &lt; 1.00 (sublinear) | PASS | 200 ms at N = 1, 1000 ms at N = 16 |
| disk | artifacts per worktree | 0.0 MB | ≤ 10.0 MB | PASS | 10 files; HD_CACHE 20.3 MB, shared per user, not counted |
| disk | toolchain, once per machine | 37.5 MB | recorded, no target | PASS | toolchain files: /home/runner/work/hd-lang/hd-lang/target/dist/hd |
| parallel-speedup | speedup, 50k lines, 4 threads vs 1 | 2.18x | ≥ 2.40x | FAIL | by --jobs |
| cache-contention | dependency cache, 8 concurrent fetches: no corruption | intact | no corruption | PASS |  |
| cache-contention | dependency cache, 8 concurrent fetches: fetched once | 2 | ≤ 2, one check's connections | PASS | connections to the remote |
| cache-contention | compilation cache, 8 concurrent checks: no corruption | intact | no corruption | PASS |  |
| cache-contention | compilation cache, 8 concurrent checks: written once | 36 files | the files of one check's cache | PASS | one check alone: 36 files |
| cache-growth | cache size after 100 edits, cap 5 MB | 4.5 MB | ≤ 5.0 MB | PASS | cap set by HD_CACHE_MAX_SIZE |
| io-per-check | source files read, warm check after one edit | 1 | ≤ 1 | PASS | 80 stat'ed; 79 source files; edited src/m039.hd |
| fetch-dedup | connections to the remote, 4 worktrees | 2 | = the first worktree's | PASS | the first worktree's: 2 |

## Pillar 3

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| proptest-perf | property cases per second | 94k/s | ≥ 100k/s | FAIL | 6000 extra cases took 64 ms; hd test, median of 3 |
| proptest-perf | time to shrink a known failure | 0.0 ms | ≤ 1000 ms | PASS | shrink=500 minus shrink=0, median of 3 |
| unit-test-perf | 1,000 unit tests, warm | 52 ms | ≤ 1000 ms | PASS | the run reports 1000 of 1000 passed |
| unit-test-perf | overhead per unit test | 0.0 ms | ≤ 1.0 ms | PASS | 100 tests: 20 ms |
| integration-test-perf | setup per integration test program | 1.1 ms | ≤ 20 ms | PASS | 10 programs: 36 ms for 21 tests, 1.7 ms per test |
| integration-test-perf | total time growth in programs | 0.464 | exponent &lt; 1 (sublinear) | PASS | beyond the 0-program run: 9.0 ms at 2, 19 ms at 10 programs |
| integration-test-perf | cost per doc test | 5.0 ms | ≤ 20 ms | PASS | 10 doc tests: 66 ms; the run reports 11 of 11 passed |
| runtime | geomean hd / Node | 0.22x | ≤ 1.50x | PASS | 5 cases |
| runtime | fib: hd / Node | 0.42x | ≤ 3.00x | PASS | hd 3.1 ms (p10 3.1, p90 3.2), Node 7.4 ms; release build, run as hd FILE.cwasm |
| runtime | sum: hd / Node | 0.08x | ≤ 3.00x | PASS | hd 3.9 ms (p10 3.9, p90 4.0), Node 50 ms; release build, run as hd FILE.cwasm |
| runtime | string-build: hd / Node | 0.17x | ≤ 3.00x | PASS | hd 0.9 ms (p10 0.9, p90 0.9), Node 5.4 ms; release build, run as hd FILE.cwasm |
| runtime | map: hd / Node | 0.47x | ≤ 3.00x | PASS | hd 3.2 ms (p10 3.1, p90 3.2), Node 7.0 ms; release build, run as hd FILE.cwasm |
| runtime | sort: hd / Node | 0.23x | ≤ 3.00x | PASS | hd 4.6 ms (p10 4.5, p90 4.8), Node 20 ms; release build, run as hd FILE.cwasm |
| allocations | counted loop, bytes per iteration | 0.00 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | list loop, bytes per iteration | 0.00 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | map loop, bytes per iteration | 0.02 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | iterator chain, bytes per iteration | 0.00 B/iter | ≤ 1 allocation (≤ 32 B/iter) | PASS | release build, run as hd FILE.wasm |
| size-startup-heap | tiny program, release Wasm size | 5102 B | ≤ 2048 B | FAIL | benchmarks: fib 4821 B, sum 4593 B, string-build 7451 B, map 6708 B, sort 11950 B |
| size-startup-heap | tiny program, start to first output | 3.0 ms | ≤ 5.0 ms | PASS | release build, run as hd FILE.cwasm |
| size-startup-heap | peak heap, map: hd / Node | 0.47x | ≤ 2.00x | PASS | hd +6.5 MB, Node +13.7 MB over an empty program |
| size-startup-heap | peak heap, string-build: hd / Node | 0.13x | ≤ 2.00x | PASS | hd +2.5 MB, Node +19.6 MB over an empty program |
| host-call-overhead | Console println, per call | 1.8 µs | ≤ 1.0 µs | FAIL | 100000 calls; release build, run as hd FILE.cwasm |
| host-call-overhead | Fs read_text!, per call | 4.0 µs | ≤ 10 µs | PASS | 10000 calls; release build, run as hd FILE.cwasm |
| host-call-overhead | serde boundary (list_dir!), per call | 10 µs | ≤ 5.0 µs | FAIL | 10000 calls; release build, run as hd FILE.cwasm |
| suspension-overhead | await of a ready value, per await | 0.00 ns | ≤ 100 ns | PASS | -5.0 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | all! of two ready tasks, throughput | 16.0M/s | ≥ 1.0M/s | PASS | 125 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | race! of two ready tasks, throughput | 10.0M/s | ≥ 1.0M/s | PASS | 200 ns per iteration; release build, run as hd FILE.cwasm |
| serde-throughput | JSON encode, hd / Node MB/s | 0.22x | ≥ 0.50x | FAIL | median of 7 interleaved paired ratios; hd 131 MB/s (45488 B document), Node 601 MB/s; HD work 418 ms over 1260 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| serde-throughput | JSON decode, hd / Node MB/s | 0.25x | ≥ 0.50x | FAIL | median of 7 interleaved paired ratios; hd 56 MB/s (45488 B document), Node 218 MB/s; HD work 422 ms over 540 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | string build, hd / Node MB/s | 6.16x | ≥ 0.50x | PASS | median of 7 interleaved paired ratios; hd 1102 MB/s (1088890 B document), Node 174 MB/s; HD work 471 ms over 500 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | split, hd / Node MB/s | 1.93x | ≥ 0.50x | PASS | median of 7 interleaved paired ratios; hd 734 MB/s (1088890 B document), Node 362 MB/s; HD work 453 ms over 320 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | regex find_all, hd / Node MB/s | 0.56x | ≥ 0.50x | PASS | median of 7 interleaved paired ratios; hd 58 MB/s (1088890 B document), Node 104 MB/s; HD work 541 ms over 30 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| dead-code | Wasm bytes per 1,000 lines | 5206 B | ≤ 10240 B | PASS | 11499 B at 1075 lines, 58359 B at 10076 lines; release build, run as hd FILE.wasm |
| dead-code | no unused std in the program | none | none | PASS | 908 B either way; checked sizes, and import and export names |
| long-run-memory | RSS growth after warm-up, 1 min | 0.0 MB | ≤ 10.0 MB | PASS | 17758000 requests; RSS 26.0 MB after warm-up, 26.0 MB at the end; release build, run as hd FILE.cwasm |

## Correctness gate

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| conformance | pass rate, known failures excluded | 100.0% | ≥ 100.0% | PASS | 10436 of 10436 unlisted cases passed |
| conformance | listed known failures | 0 | ≤ 0 | PASS | KNOWN_FAILURES.tsv |
| incremental-soundness | incremental equals clean, after each edit | 100.0% | ≥ 100.0% | PASS | 20 of 20 runs matched over 16 edits |

## Recent runs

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
- [2026-11-29T04](daily/2026-11-29T04.json)
- [2026-11-28T20](daily/2026-11-28T20.json)
