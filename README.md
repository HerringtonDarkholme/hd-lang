# Daily goal metrics

Finished: 2026-12-25T18:44:56.738Z. Commit: 486b94138f67d4d91ef5b844550c95cdffc1d64a.
Machine: ubuntu-latest, 4 CPUs (Intel(R) Xeon(R) 6973P-C).
Compiler: target/dist/hd.

293 passed, 19 failed, 17 n/a.

Timing movements of 10% or less are flagged as noise, not regressions.

## Changed since the previous run

- edit-latency: p95 check after a body edit: pass 34 ms → pass 38 ms
- edit-latency: p50 check after a signature edit: pass 43 ms → fail 60 ms
- edit-latency: p95 check after a signature edit: pass 50 ms → pass 83 ms
- cold-check: median cold check, 10k lines: pass 192 ms → pass 386 ms
- build-latency: num-hd dev cold: pass 1787 ms → pass 2062 ms
- build-latency: num-hd dev warm: pass 7 ms → pass 8 ms
- test-latency: median edit-then-test: pass 96 ms → pass 190 ms
- pathological: overlapping-from: time at 4x: pass 51 ms → pass 59 ms
- pathological: overlapping-from: peak RSS at 4x: pass 69.1 MB → pass 78.6 MB
- pathological: deep-blocks: peak RSS at 4x: pass 69.1 MB → pass 76.6 MB
- pathological: method-chain: peak RSS at 4x: pass 71.3 MB → pass 81.5 MB
- pathological: iterator-chain: peak RSS at 4x: pass 69.7 MB → pass 79.4 MB
- pathological: wide-list-literal: time at 4x: pass 102 ms → pass 113 ms
- pathological: deep-generic: peak RSS at 4x: pass 67.7 MB → pass 77.3 MB
- pathological: big-file: time at 4x: pass 180 ms → pass 201 ms
- scale: if-nest fmt: pass 12.08x → pass 27.10x
- scale: block-nest fmt: pass 12.23x → pass 22.66x
- scale: for-nest fmt: pass 11.60x → pass 23.53x
- scale: while-nest fmt: pass 12.08x → pass 27.10x
- scale: match-nest fmt: pass 12.83x → pass 14.62x
- scale: closure-nest fmt: pass 9.16x → pass 15.25x
- scale: bit-nest fmt: pass 4.00x → pass 15.74x
- scale: tuple-nest fmt: pass 4.00x → pass 42.95x
- scale: tuple-nest-string fmt: pass 4.00x → pass 30.72x
- scale: call-nest build: pass 3.09x → pass 4.01x
- scale: fn-nest fmt: pass 10.74x → pass 19.10x
- fmt: hd fmt, 10k lines: pass 19 ms → pass 181 ms
- resources: warm check, 10k lines: peak RSS: pass 27.9 MB → pass 34.4 MB
- resources: check --tests, num-hd, 2 workers, cold: pass 686 ms, 126.4 MB → pass 1131 ms, 157.4 MB
- resources: check --tests, num-hd, 2 workers, warm: pass 12 ms, 21.5 MB → pass 16 ms, 30.0 MB
- resources: check --tests, num-hd, 2 workers, edit: pass 146 ms, 98.5 MB → pass 295 ms, 119.7 MB
- startup: hd --version: wall time: pass 2.0 ms → pass 3.0 ms
- startup: hd check empty.hd, just written: wall time: pass 3.0 ms → pass 4.0 ms
- startup: hd check empty.hd, just written: peak RSS: fail 18.4 MB → fail 23.9 MB
- startup: hd check empty.hd, settled: CPU time: pass 2.0 ms → pass 2.5 ms
- startup: hd check empty.hd, settled: peak RSS: fail 16.2 MB → fail 23.9 MB
- concurrency: distinct edits, p95 latency at N = 4 vs N = 1: fail 2.17x → fail 1.95x
- parallel-speedup: speedup, 50k lines, 4 threads on 2 cores vs 1: pass 2.31x → pass 2.07x
- cache-growth: cache size after 100 edits, cap 5 MB: pass 4.5 MB → fail 5.1 MB
- unit-test-perf: 1,000 unit tests, warm: pass 37 ms → pass 41 ms
- unit-test-perf: overhead per unit test: pass 27 µs → pass 31 µs
- host-call-overhead: Console println, per call: fail 1.1 µs → fail 1.5 µs
- host-call-overhead: Fs read_text!, per call: pass 2.9 µs → pass 3.4 µs
- host-call-overhead: serde boundary (list_dir!), per call: fail 6.8 µs → fail 7.9 µs
- suspension-overhead: await of a ready value, per await: n/a noise → pass 5.0 ns
- text-throughput: regex find_all, hd / Node MB/s: pass 1.07x → pass 0.87x

## Pillar 1

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| edit-latency | p50 check after a body edit | 33 ms | ≤ 50 ms | PASS | body edits in order (ms): 33, 31, 32, 30, 31, 35, 32, 33, 32, 33, 30, 33, 33, 38, 35, 33, 36, 36, 38, 33 Timing change ≤10%: noise. |
| edit-latency | p95 check after a body edit | 38 ms | ≤ 200 ms | PASS | body edits in order (ms): 33, 31, 32, 30, 31, 35, 32, 33, 32, 33, 30, 33, 33, 38, 35, 33, 36, 36, 38, 33 |
| edit-latency | p50 check after a signature edit | 60 ms | ≤ 50 ms | FAIL | signature edits in order (ms): 83, 86, 79, 79, 74, 72, 72, 65, 62, 61, 60, 58, 55, 49, 49, 49, 46, 41, 37, 38 |
| edit-latency | p95 check after a signature edit | 83 ms | ≤ 200 ms | PASS | signature edits in order (ms): 83, 86, 79, 79, 74, 72, 72, 65, 62, 61, 60, 58, 55, 49, 49, 49, 46, 41, 37, 38 |
| cold-check | median cold check, 10k lines | 386 ms | ≤ 1000 ms | PASS |  |
| build-latency | num-hd dev cold | 2062 ms | successful completion | PASS | bench executable, two workers, wall time |
| build-latency | num-hd dev warm | 8 ms | successful completion | PASS | bench executable, two workers, wall time |
| build-latency | num-hd dev edit | 271 ms | successful completion | PASS | bench executable, two workers, wall time Timing change ≤10%: noise. |
| test-latency | median edit-then-test | 190 ms | ≤ 300 ms | PASS |  |
| test-latency | num-hd dev cold | 21637 ms | successful completion | PASS | full workspace, 262 passed, two workers, wall time including execution Timing change ≤10%: noise. |
| test-latency | num-hd dev warm | 6991 ms | successful completion | PASS | full workspace, 262 passed, two workers, wall time including execution Timing change ≤10%: noise. |
| test-latency | num-hd dev edit | 7896 ms | successful completion | PASS | full workspace, 262 passed, two workers, wall time including execution Timing change ≤10%: noise. |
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
| pathological | overlapping-from: time at 4x | 59 ms | ≤ 2000 ms | PASS |  |
| pathological | overlapping-from: peak RSS at 4x | 78.6 MB | ≤ 200.0 MB | PASS |  |
| pathological | overlapping-from: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 43.0 → 59.0 ms, start-up 31.0 ms |
| pathological | deep-blocks: time at 4x | 31 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | deep-blocks: peak RSS at 4x | 76.6 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-blocks: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 31.0 → 31.0 ms, start-up 31.0 ms |
| pathological | deep-parens: time at 4x | 26 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | deep-parens: peak RSS at 4x | 75.2 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-parens: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 28.0 → 26.0 ms, start-up 31.0 ms |
| pathological | method-chain: time at 4x | 31 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | method-chain: peak RSS at 4x | 81.5 MB | ≤ 200.0 MB | PASS |  |
| pathological | method-chain: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 28.0 → 31.0 ms, start-up 31.0 ms |
| pathological | iterator-chain: time at 4x | 36 ms | ≤ 2000 ms | PASS |  |
| pathological | iterator-chain: peak RSS at 4x | 79.4 MB | ≤ 200.0 MB | PASS |  |
| pathological | iterator-chain: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 36.0 → 36.0 ms, start-up 31.0 ms |
| pathological | wide-list-literal: time at 4x | 113 ms | ≤ 2000 ms | PASS |  |
| pathological | wide-list-literal: peak RSS at 4x | 107.3 MB | ≤ 200.0 MB | PASS |  |
| pathological | wide-list-literal: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 73.0 → 113.0 ms, start-up 31.0 ms |
| pathological | large-enum-match: time at 4x | 37 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | large-enum-match: peak RSS at 4x | 79.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | large-enum-match: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 31.0 → 37.0 ms, start-up 31.0 ms |
| pathological | deep-generic: time at 4x | 28 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | deep-generic: peak RSS at 4x | 77.3 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-generic: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 28.0 → 28.0 ms, start-up 31.0 ms |
| pathological | question-chain: time at 4x | 34 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | question-chain: peak RSS at 4x | 78.8 MB | ≤ 200.0 MB | PASS |  |
| pathological | question-chain: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 30.0 → 34.0 ms, start-up 31.0 ms |
| pathological | big-file: time at 4x | 201 ms | ≤ 2000 ms | PASS |  |
| pathological | big-file: peak RSS at 4x | 116.8 MB | ≤ 200.0 MB | PASS |  |
| pathological | big-file: growth exponent | 1.03 | ≤ 1.30 | PASS | 2x→4x; 114.0 → 201.0 ms, start-up 31.0 ms |
| scale | fn-items check | 4.10x | ≤ 5x | PASS | hashes 148517 → 608604 (4.10x, limit 5.00x) |
| scale | fn-items fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 51000 → 204000 (4.00x, limit 5.00x) |
| scale | fn-items build | 4.06x | ≤ 5x | PASS | hashes 441553 → 1792222 (4.06x, limit 5.00x) |
| scale | bang-chain check | 4.10x | ≤ 5x | PASS | hashes 141703 → 580561 (4.10x, limit 5.00x) |
| scale | bang-chain fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 43000 → 172000 (4.00x, limit 5.00x) |
| scale | bang-chain build | 4.06x | ≤ 5x | PASS | hashes 435764 → 1769132 (4.06x, limit 5.00x) |
| scale | struct-items check | 4.12x | ≤ 5x | PASS | hashes 159739 → 658159 (4.12x, limit 5.00x) |
| scale | struct-items fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 96000 → 384000 (4.00x, limit 5.00x) |
| scale | struct-items build | 4.03x | ≤ 5x | PASS | hashes 597729 → 2408649 (4.03x, limit 5.00x) |
| scale | enum-items check | 4.08x | ≤ 5x | PASS | hashes 414874 → 1693708 (4.08x, limit 5.00x) |
| scale | enum-items fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 188000 → 752000 (4.00x, limit 5.00x) |
| scale | enum-items build | 4.04x | ≤ 5x | PASS | hashes 1241819 → 5010802 (4.04x, limit 5.00x) |
| scale | trait-items check | 4.02x | ≤ 5x | PASS | hashes 765986 → 3082993 (4.02x, limit 5.00x) |
| scale | trait-items fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 184000 → 736000 (4.00x, limit 5.00x) |
| scale | trait-items build | 4.03x | ≤ 5x | PASS | hashes 1546646 → 6231811 (4.03x, limit 5.00x) |
| scale | impl-methods check | 4.11x | ≤ 5x | PASS | hashes 238516 → 980822 (4.11x, limit 5.00x) |
| scale | impl-methods fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 72000 → 288000 (4.00x, limit 5.00x) |
| scale | impl-methods build | 4.06x | ≤ 5x | PASS | hashes 647593 → 2629497 (4.06x, limit 5.00x) |
| scale | traits-of-one-struct check | 4.06x | ≤ 5x | PASS | hashes 541847 → 2198245 (4.06x, limit 5.00x) |
| scale | traits-of-one-struct fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 121000 → 484000 (4.00x, limit 5.00x) |
| scale | traits-of-one-struct build | 4.05x | ≤ 5x | PASS | hashes 1046068 → 4236207 (4.05x, limit 5.00x) |
| scale | impls-of-one-trait check | 4.06x | ≤ 5x | PASS | hashes 483706 → 1965247 (4.06x, limit 5.00x) |
| scale | impls-of-one-trait fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 121000 → 484000 (4.00x, limit 5.00x) |
| scale | impls-of-one-trait build | 4.03x | ≤ 5x | PASS | hashes 1348409 → 5440110 (4.03x, limit 5.00x) |
| scale | operator-impls check | 4.06x | ≤ 5x | PASS | hashes 609953 → 2475089 (4.06x, limit 5.00x) |
| scale | operator-impls fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 188000 → 752000 (4.00x, limit 5.00x) |
| scale | operator-impls build | 4.04x | ≤ 5x | PASS | hashes 1364406 → 5509469 (4.04x, limit 5.00x) |
| scale | derive-items check | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | derive-items fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 164000 → 656000 (4.00x, limit 5.00x) |
| scale | derive-items build | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | dyn-values check | 4.05x | ≤ 5x | PASS | hashes 701199 → 2836708 (4.05x, limit 5.00x) |
| scale | dyn-values fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 128000 → 512000 (4.00x, limit 5.00x) |
| scale | dyn-values build | 4.00x | ≤ 5x | PASS | scope_probes 10500 → 42000 (4.00x, limit 5.00x) |
| scale | consts check | 4.19x | ≤ 5x | PASS | hashes 40162 → 168110 (4.19x, limit 5.00x) |
| scale | consts fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 30001 → 120001 (4.00x, limit 5.00x) |
| scale | consts build | 4.03x | ≤ 5x | PASS | hashes 201760 → 813675 (4.03x, limit 5.00x) |
| scale | local-items check | 4.05x | ≤ 5x | PASS | hashes 451109 → 1829160 (4.05x, limit 5.00x) |
| scale | local-items fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 163000 → 652000 (4.00x, limit 5.00x) |
| scale | local-items build | 4.03x | ≤ 5x | PASS | hashes 1197983 → 4829558 (4.03x, limit 5.00x) |
| scale | syntax-items check | 4.00x | ≤ 5x | PASS | item_body_checks 1900 → 7600 (4.00x, limit 5.00x) |
| scale | syntax-items fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 656400 → 2625600 (4.00x, limit 5.00x) |
| scale | syntax-items build | 4.00x | ≤ 5x | PASS | item_body_checks 1900 → 7600 (4.00x, limit 5.00x) |
| scale | struct-chain check | 4.14x | ≤ 5x | PASS | hashes 103914 → 429929 (4.14x, limit 5.00x) |
| scale | struct-chain fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 42000 → 168000 (4.00x, limit 5.00x) |
| scale | struct-chain-values check | 4.07x | ≤ 5x | PASS | hashes 86506 → 351739 (4.07x, limit 5.00x) |
| scale | struct-chain-values fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 30800 → 123200 (4.00x, limit 5.00x) |
| scale | struct-chain-values build | 4.00x | ≤ 5x | PASS | hashes 208396 → 834345 (4.00x, limit 5.00x) |
| scale | modules check | 4.03x | ≤ 5x | PASS | hashes 627510 → 2530696 (4.03x, limit 5.00x) |
| scale | modules fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 76001 → 304001 (4.00x, limit 5.00x) |
| scale | modules build | 4.03x | ≤ 5x | PASS | hashes 930953 → 3755598 (4.03x, limit 5.00x) |
| scale | use-names check | 4.09x | ≤ 5x | PASS | hashes 158312 → 647195 (4.09x, limit 5.00x) |
| scale | use-names fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 74005 → 296005 (4.00x, limit 5.00x) |
| scale | use-names build | 4.05x | ≤ 5x | PASS | hashes 451892 → 1830719 (4.05x, limit 5.00x) |
| scale | generic-fns check | 4.10x | ≤ 5x | PASS | hashes 222648 → 913045 (4.10x, limit 5.00x) |
| scale | generic-fns fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 85000 → 340000 (4.00x, limit 5.00x) |
| scale | generic-fns build | 4.04x | ≤ 5x | PASS | hashes 769060 → 3105644 (4.04x, limit 5.00x) |
| scale | generic-params check | 4.01x | ≤ 5x | PASS | hashes 8940 → 35806 (4.01x, limit 5.00x) |
| scale | generic-params fmt | 3.97x | ≤ 4.97x | PASS | stage_copied_bytes 6055 → 24055 (3.97x, limit 4.97x) |
| scale | generic-params build | 4.00x | ≤ 5x | PASS | scope_probes 500 → 2000 (4.00x, limit 5.00x) |
| scale | param-bounds check | 4.07x | ≤ 5x | PASS | hashes 39722 → 161483 (4.07x, limit 5.00x) |
| scale | param-bounds fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 14207 → 56807 (4.00x, limit 5.00x) |
| scale | param-bounds build | 4.05x | ≤ 5x | PASS | hashes 50965 → 206461 (4.05x, limit 5.00x) |
| scale | type-defaults check | 4.00x | ≤ 5x | PASS | allocs 574567 → 2299965 (4.00x, limit 5.00x) |
| scale | type-defaults fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 240000 → 960000 (4.00x, limit 5.00x) |
| scale | type-defaults build | 4.01x | ≤ 5x | PASS | hashes 1762165 → 7068966 (4.01x, limit 5.00x) |
| scale | alias-chain check | 4.00x | ≤ 5x | PASS | type_nodes 2999 → 11999 (4.00x, limit 5.00x) |
| scale | alias-chain fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 18400 → 73600 (4.00x, limit 5.00x) |
| scale | alias-chain build | 4.00x | ≤ 5x | PASS | type_nodes 2999 → 11999 (4.00x, limit 5.00x) |
| scale | row-chain check | 4.08x | ≤ 5x | PASS | hashes 171595 → 700233 (4.08x, limit 5.00x) |
| scale | row-chain fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 70000 → 280000 (4.00x, limit 5.00x) |
| scale | row-chain build | 4.05x | ≤ 5x | PASS | hashes 508335 → 2058811 (4.05x, limit 5.00x) |
| scale | row-traits check | 4.00x | ≤ 5x | PASS | stage_copied_bytes 62036 → 248148 (4.00x, limit 5.00x) |
| scale | row-traits fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 14801 → 59201 (4.00x, limit 5.00x) |
| scale | row-traits build | 4.00x | ≤ 5x | PASS | stage_copied_bytes 62036 → 248148 (4.00x, limit 5.00x) |
| scale | closures check | 4.03x | ≤ 5x | PASS | hashes 137155 → 552311 (4.03x, limit 5.00x) |
| scale | closures fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 56000 → 224000 (4.00x, limit 5.00x) |
| scale | closures build | 4.01x | ≤ 5x | PASS | hashes 678459 → 2721306 (4.01x, limit 5.00x) |
| scale | generic-local-fns check | 4.08x | ≤ 5x | PASS | hashes 190998 → 779941 (4.08x, limit 5.00x) |
| scale | generic-local-fns fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 84000 → 336000 (4.00x, limit 5.00x) |
| scale | generic-local-fns build | 4.02x | ≤ 5x | PASS | hashes 975540 → 3925616 (4.02x, limit 5.00x) |
| scale | let-statements check | 4.14x | ≤ 5x | PASS | hashes 30768 → 127261 (4.14x, limit 5.00x) |
| scale | let-statements fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 40000 → 160000 (4.00x, limit 5.00x) |
| scale | let-statements build | 4.11x | ≤ 5x | PASS | hashes 247186 → 1016756 (4.11x, limit 5.00x) |
| scale | matches check | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | matches fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 94000 → 376000 (4.00x, limit 5.00x) |
| scale | matches build | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | enum-arms check | 4.25x | ≤ 5x | PASS | hashes 50211 → 213388 (4.25x, limit 5.00x) |
| scale | enum-arms fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 45000 → 180000 (4.00x, limit 5.00x) |
| scale | enum-arms build | 4.06x | ≤ 5x | PASS | hashes 186670 → 758390 (4.06x, limit 5.00x) |
| scale | tuple-patterns check | 4.06x | ≤ 5x | PASS | hashes 92879 → 377149 (4.06x, limit 5.00x) |
| scale | tuple-patterns fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 55000 → 220000 (4.00x, limit 5.00x) |
| scale | tuple-patterns build | 4.01x | ≤ 5x | PASS | hashes 381472 → 1529012 (4.01x, limit 5.00x) |
| scale | range-patterns check | 4.07x | ≤ 5x | PASS | hashes 208503 → 849387 (4.07x, limit 5.00x) |
| scale | range-patterns fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 118000 → 472000 (4.00x, limit 5.00x) |
| scale | range-patterns build | 4.03x | ≤ 5x | PASS | hashes 735279 → 2965443 (4.03x, limit 5.00x) |
| scale | wide-struct check | 4.14x | ≤ 5x | PASS | hashes 43291 → 179138 (4.14x, limit 5.00x) |
| scale | wide-struct fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 54013 → 216013 (4.00x, limit 5.00x) |
| scale | wide-struct build | 4.02x | ≤ 5x | PASS | hashes 215051 → 864884 (4.02x, limit 5.00x) |
| scale | call-args check | 4.00x | ≤ 5x | PASS | type_nodes 400 → 1600 (4.00x, limit 5.00x) |
| scale | call-args fmt | 3.97x | ≤ 4.97x | PASS | stage_copied_bytes 1615 → 6415 (3.97x, limit 4.97x) |
| scale | call-args build | 4.00x | ≤ 5x | PASS | lexed_bytes 400 → 1600 (4.00x, limit 5.00x) |
| scale | binary-chain check | 4.00x | ≤ 5x | PASS | stage_copied_bytes 25124 → 100500 (4.00x, limit 5.00x) |
| scale | binary-chain fmt | 3.99x | ≤ 4.99x | PASS | stage_copied_bytes 8016 → 32016 (3.99x, limit 4.99x) |
| scale | binary-chain build | 4.01x | ≤ 5x | PASS | use_facts 6488 → 25988 (4.01x, limit 5.00x) |
| scale | interpolation check | 4.00x | ≤ 5x | PASS | lexed_bytes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | interpolation fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 3000 → 12000 (4.00x, limit 5.00x) |
| scale | interpolation build | 4.08x | ≤ 5x | PASS | hashes 753406 → 3073746 (4.08x, limit 5.00x) |
| scale | list-literal check | 4.00x | ≤ 5x | PASS | hashes 68367 → 273505 (4.00x, limit 5.00x) |
| scale | list-literal fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 12015 → 48015 (4.00x, limit 5.00x) |
| scale | list-literal build | 4.00x | ≤ 5x | PASS | hashes 367842 → 1471804 (4.00x, limit 5.00x) |
| scale | method-chain check | 4.00x | ≤ 5x | PASS | trait_lookup 500 → 2000 (4.00x, limit 5.00x) |
| scale | method-chain fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 15991 → 63991 (4.00x, limit 5.00x) |
| scale | method-chain build | 4.00x | ≤ 5x | PASS | trait_lookup 500 → 2000 (4.00x, limit 5.00x) |
| scale | pipe-chain check | 4.00x | ≤ 5x | PASS | stage_copied_bytes 26624 → 106500 (4.00x, limit 5.00x) |
| scale | pipe-chain fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 11000 → 44000 (4.00x, limit 5.00x) |
| scale | pipe-chain build | 4.00x | ≤ 5x | PASS | stage_copied_bytes 26624 → 106500 (4.00x, limit 5.00x) |
| scale | question-chain check | 4.00x | ≤ 5x | PASS | stage_copied_bytes 103936 → 415748 (4.00x, limit 5.00x) |
| scale | question-chain fmt | 4.00x | ≤ 5x | PASS | stage_copied_bytes 17000 → 68000 (4.00x, limit 5.00x) |
| scale | question-chain build | 4.00x | ≤ 5x | PASS | stage_copied_bytes 103936 → 415748 (4.00x, limit 5.00x) |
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
| scale | option-nest build | 4.11x | ≤ 5x | PASS | hashes 10253 → 42103 (4.11x, limit 5.00x) |
| scale | list-type-nest check | 4.11x | ≤ 5x | PASS | hashes 5953 → 24450 (4.11x, limit 5.00x) |
| scale | list-type-nest fmt | 88.21x | ≤ 110.26x | PASS | stage_copied_bytes 411 → 36254 (88.21x, limit 110.26x) |
| scale | list-type-nest build | 4.05x | ≤ 5x | PASS | allocs 239975 → 971554 (4.05x, limit 5.00x) |
| scale | generic-nest check | 4.30x | ≤ 5x | PASS | hashes 1139 → 4903 (4.30x, limit 5.00x) |
| scale | generic-nest fmt | 34.75x | ≤ 43.44x | PASS | stage_copied_bytes 112 → 3892 (34.75x, limit 43.44x) |
| scale | generic-nest build | 4.14x | ≤ 5x | PASS | hashes 5844 → 24201 (4.14x, limit 5.00x) |
| scale | paren-nest check | 4.00x | ≤ 5x | PASS | stage_copied_bytes 1352 → 5408 (4.00x, limit 5.00x) |
| scale | paren-nest fmt | 123.21x | ≤ 154.02x | PASS | stage_copied_bytes 214 → 26368 (123.21x, limit 154.02x) |
| scale | paren-nest build | 4.18x | ≤ 5x | PASS | hashes 739 → 3087 (4.18x, limit 5.00x) |
| scale | arith-nest check | 4.00x | ≤ 5x | PASS | stage_copied_bytes 3152 → 12612 (4.00x, limit 5.00x) |
| scale | arith-nest fmt | 15.03x | ≤ 18.79x | PASS | stage_copied_bytes 2116 → 31808 (15.03x, limit 18.79x) |
| scale | arith-nest build | 4.04x | ≤ 5x | PASS | use_facts 1028 → 4148 (4.04x, limit 5.00x) |
| scale | bool-nest check | 3.99x | ≤ 5x | PASS | stage_copied_bytes 2376 → 9492 (3.99x, limit 5.00x) |
| scale | bool-nest fmt | 16.90x | ≤ 21.12x | PASS | stage_copied_bytes 1606 → 27136 (16.90x, limit 21.12x) |
| scale | bool-nest build | 4.18x | ≤ 5x | PASS | hashes 2557 → 10684 (4.18x, limit 5.00x) |
| scale | bit-nest check | 4.00x | ≤ 5x | PASS | lexed_bytes 512 → 2048 (4.00x, limit 5.00x) |
| scale | bit-nest fmt | 15.74x | ≤ 19.67x | PASS | stage_copied_bytes 11954 → 188114 (15.74x, limit 19.67x) |
| scale | bit-nest build | 4.02x | ≤ 5x | PASS | use_facts 1860 → 7476 (4.02x, limit 5.00x) |
| scale | tuple-nest check | 4.04x | ≤ 5x | PASS | hashes 2034 → 8224 (4.04x, limit 5.00x) |
| scale | tuple-nest fmt | 42.95x | ≤ 53.69x | PASS | stage_copied_bytes 1855 → 79680 (42.95x, limit 53.69x) |
| scale | tuple-nest build | 4.00x | ≤ 5x | PASS | lexed_bytes 336 → 1344 (4.00x, limit 5.00x) |
| scale | tuple-nest-string check | 4.02x | ≤ 5x | PASS | hashes 2053 → 8245 (4.02x, limit 5.00x) |
| scale | tuple-nest-string fmt | 30.72x | ≤ 38.4x | PASS | stage_copied_bytes 2606 → 80064 (30.72x, limit 38.40x) |
| scale | tuple-nest-string build | 4.31x | ≤ 5x | PASS | control 406 → 1750 (4.31x, limit 5.00x) |
| scale | if-expr-nest check | 3.97x | ≤ 5x | PASS | stage_copied_bytes 2336 → 9280 (3.97x, limit 5.00x) |
| scale | if-expr-nest fmt | 20.42x | ≤ 25.53x | PASS | stage_copied_bytes 556 → 11356 (20.42x, limit 25.53x) |
| scale | if-expr-nest build | 3.97x | ≤ 5x | PASS | stage_copied_bytes 2336 → 9280 (3.97x, limit 5.00x) |
| scale | call-nest check | 4.01x | ≤ 5x | PASS | stage_copied_bytes 1396 → 5592 (4.01x, limit 5.00x) |
| scale | call-nest fmt | 137.50x | ≤ 171.88x | PASS | stage_copied_bytes 128 → 17600 (137.50x, limit 171.88x) |
| scale | call-nest build | 4.01x | ≤ 5x | PASS | stage_copied_bytes 1396 → 5592 (4.01x, limit 5.00x) |
| scale | index-nest check | 4.04x | ≤ 5x | PASS | hashes 3679 → 14880 (4.04x, limit 5.00x) |
| scale | index-nest fmt | 149.60x | ≤ 187x | PASS | stage_copied_bytes 128 → 19149 (149.60x, limit 187.00x) |
| scale | index-nest build | 4.02x | ≤ 5x | PASS | hashes 15782 → 63385 (4.02x, limit 5.00x) |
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
| fmt | hd fmt, 10k lines | 181 ms | ≤ 200 ms | PASS |  |
| fmt | second hd fmt changes nothing | no change | idempotent | PASS |  |
| check-cost | checked run time / unchecked run time | 2.17x | ≤ 1.30x | FAIL | median of 7 interleaved paired ratios; checked 260 ms, unchecked 120 ms |
| dev-speed | geomean dev / optimized | 2.42x | ≤ 4.00x | PASS | fib 1.01x (dev minus optimized 0.07 ms/run), sum 4.23x (dev minus optimized 15.27 ms/run), string-build 4.02x (dev minus optimized 8.47 ms/run), map 2.60x (dev minus optimized 6.13 ms/run), sort 1.86x (dev minus optimized 5.37 ms/run) |
| dev-speed | worst case dev / optimized | 4.23x | ≤ 10.00x | PASS | sum |
| proptest-perf | property cases per second | 118k/s | ≥ 100k/s | PASS | 6000 extra cases took 51 ms; hd test, median of 3 |
| proptest-perf | time to shrink a known failure | 2.0 ms | ≤ 1000 ms | PASS | seed 7, minimum price 1000, shrink=500 minus shrink=0, median of 3 |
| unit-test-perf | 1,000 unit tests, warm | 41 ms | ≤ 1000 ms | PASS |  |
| unit-test-perf | overhead per unit test | 31 µs | ≤ 1000 µs | PASS | 0 selected: 5.0 ms, 100 tests: 15 ms |
| integration-test-perf | setup per integration test program | 1.0 ms | ≤ 20 ms | PASS | 0, 2, 10: 11.0, 15.0, 22.0 ms. Fitted startup 11.9 ms. Timing change ≤10%: noise. |
| integration-test-perf | cost per doc test | 4.1 ms | ≤ 20 ms | PASS | 0, 2, 10: 10.0, 19.0, 51.0 ms. Fitted startup 10.4 ms. Timing change ≤10%: noise. |

## Pillar 2

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| resources | warm check, 10k lines: CPU time | 0.0 ms | ≤ 200 ms | PASS |  |
| resources | warm check, 10k lines: peak RSS | 34.4 MB | ≤ 50.0 MB | PASS |  |
| resources | check, small, cold | 0.48 CPU-s, 129.1 MB | completes ≤ 30 s | PASS | wall 271 ms |
| resources | check, small, warm | 0.00 CPU-s, 34.7 MB | completes ≤ 30 s | PASS | wall 7.0 ms |
| resources | test, small, cold | 1.33 CPU-s, 188.9 MB | completes ≤ 30 s | PASS | wall 737 ms |
| resources | test, small, warm | 0.01 CPU-s, 50.4 MB | completes ≤ 30 s | PASS | wall 16 ms |
| resources | build, small, cold | 1.26 CPU-s, 187.4 MB | completes ≤ 30 s | PASS | wall 683 ms |
| resources | build, small, warm | 0.00 CPU-s, 34.3 MB | completes ≤ 30 s | PASS | wall 9.0 ms |
| resources | check, 10k, cold | 0.71 CPU-s, 147.2 MB | completes ≤ 30 s | PASS | wall 399 ms |
| resources | check, 10k, warm | 0.00 CPU-s, 34.4 MB | completes ≤ 30 s | PASS | wall 8.0 ms |
| resources | test, 10k, cold | 2.03 CPU-s, 247.3 MB | completes ≤ 30 s | PASS | wall 1183 ms |
| resources | test, 10k, warm | 0.04 CPU-s, 63.1 MB | completes ≤ 30 s | PASS | wall 36 ms |
| resources | build, 10k, cold | 1.79 CPU-s, 242.0 MB | completes ≤ 30 s | PASS | wall 1005 ms |
| resources | build, 10k, warm | 0.00 CPU-s, 36.3 MB | completes ≤ 30 s | PASS | wall 8.0 ms |
| resources | check, 50k, cold | 1.68 CPU-s, 209.4 MB | completes ≤ 150 s | PASS | wall 917 ms |
| resources | check, 50k, warm | 0.00 CPU-s, 40.7 MB | completes ≤ 150 s | PASS | wall 11 ms |
| resources | test, 50k, cold | 5.00 CPU-s, 466.3 MB | completes ≤ 150 s | PASS | wall 3163 ms |
| resources | test, 50k, warm | 0.18 CPU-s, 125.0 MB | completes ≤ 150 s | PASS | wall 110 ms |
| resources | build, 50k, cold | 3.95 CPU-s, 474.4 MB | completes ≤ 150 s | PASS | wall 2294 ms |
| resources | build, 50k, warm | 0.01 CPU-s, 44.3 MB | completes ≤ 150 s | PASS | wall 13 ms |
| resources | check --tests, num-hd, 2 workers, cold | 1131 ms, 157.4 MB | completes ≤ 150 s | PASS | wall and peak RSS, median of 3 |
| resources | check --tests, num-hd, 2 workers, warm | 16 ms, 30.0 MB | completes ≤ 150 s | PASS | wall and peak RSS, median of 3 |
| resources | check --tests, num-hd, 2 workers, edit | 295 ms, 119.7 MB | completes ≤ 150 s | PASS | wall and peak RSS, median of 3 |
| long-session | RSS growth, REPL inputs 100 to 1000 | - | weekly | N/A | scheduled weekly on Sunday at 00 UTC |
| startup | hd --version: wall time | 3.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: CPU time | 1.0 ms | ≤ 20 ms | PASS | CPU per launch including shell overhead, 20 sequential invocations |
| startup | hd --version: peak RSS | 10.0 MB | ≤ 10.0 MB | FAIL | peak resident set including shared pages |
| startup | hd check empty.hd, just written: wall time | 4.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: CPU time | 2.0 ms | ≤ 20 ms | PASS | CPU per launch including shell overhead, 20 sequential invocations |
| startup | hd check empty.hd, just written: peak RSS | 23.9 MB | ≤ 10.0 MB | FAIL | peak resident set including shared pages |
| startup | hd check empty.hd, settled: wall time | 3.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: CPU time | 2.5 ms | ≤ 20 ms | PASS | CPU per launch including shell overhead, 20 sequential invocations |
| startup | hd check empty.hd, settled: peak RSS | 23.9 MB | ≤ 10.0 MB | FAIL | peak resident set including shared pages |
| concurrency | same edits, p95 latency at N = 4 vs N = 1 | 1.86x | ≤ 1.50x | FAIL | same edits, 4 logical CPUs, p95 69 ms vs solo 37 ms, 58/s, CPU/completion 40 ms |
| concurrency | same edits, p95 latency at N = 16 vs N = 1 | 6.78x | ≤ 6.00x | FAIL | same edits, 4 logical CPUs, p95 251 ms vs solo 37 ms, 64/s, CPU/completion 44 ms |
| concurrency | distinct edits, p95 latency at N = 4 vs N = 1 | 1.95x | ≤ 1.50x | FAIL | distinct edits, 4 logical CPUs, p95 72 ms vs solo 37 ms, 55/s, CPU/completion 40 ms |
| concurrency | distinct edits, p95 latency at N = 16 vs N = 1 | 7.68x | ≤ 6.00x | FAIL | distinct edits, 4 logical CPUs, p95 284 ms vs solo 37 ms, 56/s, CPU/completion 51 ms |
| disk | artifacts per worktree | 17895 B | ≤ 10.0 MB | PASS | 10 files, shared 15611506 B. Four trees: private 71580 B, shared 16680293 B, shared growth 1068787 B |
| disk | toolchain, once per machine | 44.5 MB | recorded, no target | PASS | toolchain files: /home/runner/work/hd-lang/hd-lang/target/dist/hd |
| parallel-speedup | speedup, 50k lines, 4 threads on 2 cores vs 1 | 2.07x | ≥ 1.20x | PASS | by --jobs |
| cache-contention | dependency cache, 8 concurrent fetches: no corruption | intact | no corruption | PASS |  |
| cache-contention | dependency cache, 8 concurrent fetches: fetched once | 360 B | one fetch | PASS | one check 360 pack bytes, 2 connections. Parallel: 2 connections |
| cache-contention | compilation cache, 8 concurrent checks: no corruption | intact | no corruption | PASS |  |
| cache-contention | compilation cache, 8 concurrent checks: modules checked | 9 | one cold check, zero warm | PASS | one cold check: 9.0 modules. Eight warm checks: 0.0. |
| cache-growth | cache size after 100 edits, cap 5 MB | 5.1 MB | ≤ 5.0 MB | FAIL | cap set by HD_CACHE_MAX_SIZE |
| io-per-check | source files read, warm check after one edit | 1 | ≤ 1 | PASS | 80 stat'ed; 79 source files; edited src/m039.hd |
| fetch-dedup | connections to the remote, 4 worktrees | 2 | = the first worktree's | PASS | first tree 2 connections, 360 pack bytes. Four trees 360 pack bytes. |

## Pillar 3

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| runtime | sieve: Wasmtime / go | 1.01x | ≤ 1.50x | PASS | validated output, median of 3 fresh processes, hd 151 ms, go 150 ms. Sampled 2 of 24 matched workloads. |
| runtime | sieve: Wasmtime / rust | 1.11x | ≤ 1.50x | PASS | validated output, median of 3 fresh processes, hd 151 ms, rust 136 ms. Sampled 2 of 24 matched workloads. |
| runtime | kostya-matmul: Wasmtime / go | 1.72x | ≤ 1.50x | FAIL | validated output, median of 3 fresh processes, hd 248 ms, go 144 ms. Sampled 2 of 24 matched workloads. |
| runtime | kostya-matmul: Wasmtime / rust | 1.89x | ≤ 1.50x | FAIL | validated output, median of 3 fresh processes, hd 248 ms, rust 131 ms. Sampled 2 of 24 matched workloads. |
| allocations | guest allocator calls per iteration | unknown | zero in loops, at most one in a chain | N/A | requires checked audit runtime event counters |
| size-startup-heap | tiny program, release Wasm size | 4887 B | ≤ 2048 B | FAIL | benchmarks: fib 4736 B, sum 4566 B, string-build 7722 B, map 8042 B, sort 12221 B |
| size-startup-heap | tiny program, start to first output | 2.0 ms | ≤ 5.0 ms | PASS | release build, run as hd FILE.cwasm |
| size-startup-heap | peak RSS above baseline, map: hd / Node | 0.50x | ≤ 2.00x | PASS | process RSS above empty program: hd 7.1 MB, Node 14.4 MB. Guest heap unavailable. |
| size-startup-heap | peak RSS above baseline, string-build: hd / Node | 0.11x | ≤ 2.00x | PASS | process RSS above empty program: hd 2.3 MB, Node 20.0 MB. Guest heap unavailable. |
| host-call-overhead | Console println, per call | 1.5 µs | ≤ 1.0 µs | FAIL | 100000 calls including I/O, less baseline; release build, run as hd FILE.cwasm |
| host-call-overhead | Fs read_text!, per call | 3.4 µs | ≤ 10 µs | PASS | 10000 calls including I/O, less baseline; release build, run as hd FILE.cwasm |
| host-call-overhead | serde boundary (list_dir!), per call | 7.9 µs | ≤ 5.0 µs | FAIL | 10000 calls including I/O, less baseline; release build, run as hd FILE.cwasm |
| suspension-overhead | await of a ready value, per await | 5.0 ns | ≤ 100 ns | PASS | 5.0 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | all! of two ready tasks, throughput | 20.0M/s | ≥ 1.0M/s | PASS | 100 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | race! of two ready tasks, throughput | 13.3M/s | ≥ 1.0M/s | PASS | 150 ns per iteration; release build, run as hd FILE.cwasm |
| serde-throughput | JSON encode, hd / Node MB/s | 0.37x | ≥ 0.50x | FAIL | 7 paired ratios, p25 0.37x, p75 0.38x; hd 278 MB/s (45488 B document), Node 748 MB/s; HD work 393 ms over 2520 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| serde-throughput | JSON decode, hd / Node MB/s | 0.56x | ≥ 0.50x | PASS | 7 paired ratios, p25 0.55x, p75 0.56x; hd 155 MB/s (45488 B document), Node 280 MB/s; HD work 470 ms over 1680 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | string build, hd / Node MB/s | 6.76x | ≥ 0.50x | PASS | 7 paired ratios, p25 6.62x, p75 6.85x; hd 1454 MB/s (1088890 B document), Node 215 MB/s; HD work 400 ms over 560 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | split, hd / Node MB/s | 2.01x | ≥ 0.50x | PASS | 7 paired ratios, p25 1.99x, p75 2.02x; hd 873 MB/s (1088890 B document), Node 436 MB/s; HD work 464 ms over 390 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | regex find_all, hd / Node MB/s | 0.87x | ≥ 0.50x | PASS | 7 paired ratios, p25 0.86x, p75 0.89x; hd 121 MB/s (1088890 B document), Node 139 MB/s; HD work 471 ms over 55 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| dead-code | Wasm bytes per 1,000 lines | 8444 B | ≤ 10240 B | PASS | 15926 B at 1075 lines, 91931 B at 10076 lines; release build, run as hd FILE.wasm |
| dead-code | no unused std in the program | none | none | PASS | 908 B either way; checked sizes, and import and export names |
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
- [2026-12-13T04](daily/2026-12-13T04.json)
