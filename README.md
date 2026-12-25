# Daily goal metrics

Finished: 2026-12-25T04:18:14.168Z. Commit: c993f10ed145146939163cb1508014dc96204a0b.
Machine: ubuntu-latest, 4 CPUs (Intel(R) Xeon(R) 6975P-C).
Compiler: target/dist/hd.

294 passed, 17 failed, 18 n/a.

Timing movements of 10% or less are flagged as noise, not regressions.

## Changed since the previous run

- edit-latency: p50 check after a body edit: pass 36 ms → pass 32 ms
- edit-latency: p95 check after a body edit: pass 41 ms → pass 34 ms
- build-latency: num-hd dev warm: pass 8 ms → pass 7 ms
- build-latency: num-hd dev edit: pass 310 ms → pass 278 ms
- pathological: overlapping-from: peak RSS at 4x: pass 79.2 MB → pass 69.1 MB
- pathological: deep-parens: time at 4x: pass 32 ms → pass 27 ms
- pathological: iterator-chain: time at 4x: pass 41 ms → pass 36 ms
- pathological: deep-generic: time at 4x: pass 33 ms → pass 29 ms
- pathological: question-chain: time at 4x: pass 36 ms → pass 32 ms
- startup: hd --version: wall time: pass 3.0 ms → pass 2.0 ms
- startup: hd --version: CPU time: pass 1.5 ms → pass 1.0 ms
- startup: hd check empty.hd, just written: wall time: pass 4.0 ms → pass 3.0 ms
- startup: hd check empty.hd, just written: CPU time: pass 2.5 ms → pass 2.0 ms
- concurrency: same edits, p95 latency at N = 4 vs N = 1: fail 2.12x → fail 1.83x
- disk: artifacts per worktree: pass 15166 B → pass 17895 B
- proptest-perf: property cases per second: pass 109k/s → pass 122k/s
- proptest-perf: time to shrink a known failure: n/a noise → pass 2.0 ms
- unit-test-perf: 1,000 unit tests, warm: pass 44 ms → pass 37 ms
- unit-test-perf: overhead per unit test: pass 31 µs → pass 27 µs
- host-call-overhead: Console println, per call: fail 1.4 µs → fail 1.1 µs
- suspension-overhead: await of a ready value, per await: pass 5.0 ns → n/a noise

## Pillar 1

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| edit-latency | p50 check after a body edit | 32 ms | ≤ 50 ms | PASS | body edits in order (ms): 32, 33, 32, 33, 30, 32, 33, 31, 33, 31, 31, 32, 31, 33, 37, 31, 33, 32, 34, 34 |
| edit-latency | p95 check after a body edit | 34 ms | ≤ 200 ms | PASS | body edits in order (ms): 32, 33, 32, 33, 30, 32, 33, 31, 33, 31, 31, 32, 31, 33, 37, 31, 33, 32, 34, 34 |
| edit-latency | p50 check after a signature edit | 43 ms | ≤ 50 ms | PASS | signature edits in order (ms): 45, 47, 46, 52, 50, 48, 47, 47, 46, 41, 43, 44, 40, 40, 41, 39, 36, 37, 37, 40 Timing change ≤10%: noise. |
| edit-latency | p95 check after a signature edit | 50 ms | ≤ 200 ms | PASS | signature edits in order (ms): 45, 47, 46, 52, 50, 48, 47, 47, 46, 41, 43, 44, 40, 40, 41, 39, 36, 37, 37, 40 Timing change ≤10%: noise. |
| cold-check | median cold check, 10k lines | 192 ms | ≤ 1000 ms | PASS | Timing change ≤10%: noise. |
| build-latency | num-hd dev cold | 1787 ms | successful completion | PASS | bench executable, two workers, wall time Timing change ≤10%: noise. |
| build-latency | num-hd dev warm | 7 ms | successful completion | PASS | bench executable, two workers, wall time |
| build-latency | num-hd dev edit | 278 ms | successful completion | PASS | bench executable, two workers, wall time |
| test-latency | median edit-then-test | 96 ms | ≤ 300 ms | PASS | Timing change ≤10%: noise. |
| test-latency | num-hd dev cold | 20489 ms | successful completion | PASS | full workspace, 262 passed, two workers, wall time including execution Timing change ≤10%: noise. |
| test-latency | num-hd dev warm | 7002 ms | successful completion | PASS | full workspace, 262 passed, two workers, wall time including execution Timing change ≤10%: noise. |
| test-latency | num-hd dev edit | 7614 ms | successful completion | PASS | full workspace, 262 passed, two workers, wall time including execution Timing change ≤10%: noise. |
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
| pathological | overlapping-from: time at 4x | 51 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | overlapping-from: peak RSS at 4x | 69.1 MB | ≤ 200.0 MB | PASS |  |
| pathological | overlapping-from: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 37.0 → 51.0 ms, start-up 29.0 ms |
| pathological | deep-blocks: time at 4x | 30 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | deep-blocks: peak RSS at 4x | 69.1 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-blocks: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 29.0 → 30.0 ms, start-up 29.0 ms |
| pathological | deep-parens: time at 4x | 27 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-parens: peak RSS at 4x | 71.3 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-parens: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 27.0 → 27.0 ms, start-up 29.0 ms |
| pathological | method-chain: time at 4x | 33 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | method-chain: peak RSS at 4x | 71.3 MB | ≤ 200.0 MB | PASS |  |
| pathological | method-chain: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 30.0 → 33.0 ms, start-up 29.0 ms |
| pathological | iterator-chain: time at 4x | 36 ms | ≤ 2000 ms | PASS |  |
| pathological | iterator-chain: peak RSS at 4x | 69.7 MB | ≤ 200.0 MB | PASS |  |
| pathological | iterator-chain: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 33.0 → 36.0 ms, start-up 29.0 ms |
| pathological | wide-list-literal: time at 4x | 102 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | wide-list-literal: peak RSS at 4x | 99.2 MB | ≤ 200.0 MB | PASS |  |
| pathological | wide-list-literal: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 65.0 → 102.0 ms, start-up 29.0 ms |
| pathological | large-enum-match: time at 4x | 35 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | large-enum-match: peak RSS at 4x | 73.6 MB | ≤ 200.0 MB | PASS |  |
| pathological | large-enum-match: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 31.0 → 35.0 ms, start-up 29.0 ms |
| pathological | deep-generic: time at 4x | 29 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-generic: peak RSS at 4x | 67.7 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-generic: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 30.0 → 29.0 ms, start-up 29.0 ms |
| pathological | question-chain: time at 4x | 32 ms | ≤ 2000 ms | PASS |  |
| pathological | question-chain: peak RSS at 4x | 74.3 MB | ≤ 200.0 MB | PASS |  |
| pathological | question-chain: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 31.0 → 32.0 ms, start-up 29.0 ms |
| pathological | big-file: time at 4x | 180 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | big-file: peak RSS at 4x | 111.3 MB | ≤ 200.0 MB | PASS |  |
| pathological | big-file: growth exponent | 0.97 | ≤ 1.30 | PASS | 2x→4x; 106.0 → 180.0 ms, start-up 29.0 ms |
| scale | fn-items check | 4.10x | ≤ 5x | PASS | hashes 148517 → 608604 (4.10x, limit 5.00x) |
| scale | fn-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 24500 → 98000 (4.00x, limit 5.00x) |
| scale | fn-items build | 4.06x | ≤ 5x | PASS | hashes 441553 → 1792222 (4.06x, limit 5.00x) |
| scale | bang-chain check | 4.10x | ≤ 5x | PASS | hashes 141703 → 580561 (4.10x, limit 5.00x) |
| scale | bang-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 20500 → 82000 (4.00x, limit 5.00x) |
| scale | bang-chain build | 4.06x | ≤ 5x | PASS | hashes 435764 → 1769132 (4.06x, limit 5.00x) |
| scale | struct-items check | 4.12x | ≤ 5x | PASS | hashes 159739 → 658159 (4.12x, limit 5.00x) |
| scale | struct-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 48000 → 192000 (4.00x, limit 5.00x) |
| scale | struct-items build | 4.03x | ≤ 5x | PASS | hashes 597729 → 2408650 (4.03x, limit 5.00x) |
| scale | enum-items check | 4.08x | ≤ 5x | PASS | hashes 414874 → 1693708 (4.08x, limit 5.00x) |
| scale | enum-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 94000 → 376000 (4.00x, limit 5.00x) |
| scale | enum-items build | 4.04x | ≤ 5x | PASS | hashes 1241819 → 5010802 (4.04x, limit 5.00x) |
| scale | trait-items check | 4.02x | ≤ 5x | PASS | hashes 765986 → 3082993 (4.02x, limit 5.00x) |
| scale | trait-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 90000 → 360000 (4.00x, limit 5.00x) |
| scale | trait-items build | 4.03x | ≤ 5x | PASS | hashes 1546648 → 6231811 (4.03x, limit 5.00x) |
| scale | impl-methods check | 4.11x | ≤ 5x | PASS | hashes 238516 → 980822 (4.11x, limit 5.00x) |
| scale | impl-methods fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 34000 → 136000 (4.00x, limit 5.00x) |
| scale | impl-methods build | 4.06x | ≤ 5x | PASS | hashes 647593 → 2629497 (4.06x, limit 5.00x) |
| scale | traits-of-one-struct check | 4.06x | ≤ 5x | PASS | hashes 541847 → 2198245 (4.06x, limit 5.00x) |
| scale | traits-of-one-struct fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 58500 → 234000 (4.00x, limit 5.00x) |
| scale | traits-of-one-struct build | 4.05x | ≤ 5x | PASS | hashes 1046070 → 4236209 (4.05x, limit 5.00x) |
| scale | impls-of-one-trait check | 4.06x | ≤ 5x | PASS | hashes 483594 → 1965247 (4.06x, limit 5.00x) |
| scale | impls-of-one-trait fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 58500 → 234000 (4.00x, limit 5.00x) |
| scale | impls-of-one-trait build | 4.03x | ≤ 5x | PASS | hashes 1348409 → 5440110 (4.03x, limit 5.00x) |
| scale | operator-impls check | 4.06x | ≤ 5x | PASS | hashes 609953 → 2475089 (4.06x, limit 5.00x) |
| scale | operator-impls fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 92000 → 368000 (4.00x, limit 5.00x) |
| scale | operator-impls build | 4.04x | ≤ 5x | PASS | hashes 1364407 → 5509468 (4.04x, limit 5.00x) |
| scale | derive-items check | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | derive-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 82000 → 328000 (4.00x, limit 5.00x) |
| scale | derive-items build | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | dyn-values check | 4.05x | ≤ 5x | PASS | hashes 701199 → 2836708 (4.05x, limit 5.00x) |
| scale | dyn-values fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 62000 → 248000 (4.00x, limit 5.00x) |
| scale | dyn-values build | 4.00x | ≤ 5x | PASS | scope_probes 10500 → 42000 (4.00x, limit 5.00x) |
| scale | consts check | 4.19x | ≤ 5x | PASS | hashes 40162 → 168110 (4.19x, limit 5.00x) |
| scale | consts fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | consts build | 4.03x | ≤ 5x | PASS | hashes 201760 → 813675 (4.03x, limit 5.00x) |
| scale | local-items check | 4.05x | ≤ 5x | PASS | hashes 451109 → 1829160 (4.05x, limit 5.00x) |
| scale | local-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 79500 → 318000 (4.00x, limit 5.00x) |
| scale | local-items build | 4.03x | ≤ 5x | PASS | hashes 1197870 → 4829558 (4.03x, limit 5.00x) |
| scale | syntax-items check | 4.00x | ≤ 5x | PASS | item_body_checks 1900 → 7600 (4.00x, limit 5.00x) |
| scale | syntax-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 321000 → 1284000 (4.00x, limit 5.00x) |
| scale | syntax-items build | 4.00x | ≤ 5x | PASS | item_body_checks 1900 → 7600 (4.00x, limit 5.00x) |
| scale | struct-chain check | 4.14x | ≤ 5x | PASS | hashes 103914 → 429929 (4.14x, limit 5.00x) |
| scale | struct-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 21000 → 84000 (4.00x, limit 5.00x) |
| scale | struct-chain-values check | 4.07x | ≤ 5x | PASS | hashes 86506 → 351739 (4.07x, limit 5.00x) |
| scale | struct-chain-values fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | struct-chain-values build | 4.00x | ≤ 5x | PASS | hashes 208397 → 834345 (4.00x, limit 5.00x) |
| scale | modules check | 4.03x | ≤ 5x | PASS | hashes 625010 → 2520696 (4.03x, limit 5.00x) |
| scale | modules fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 36000 → 144000 (4.00x, limit 5.00x) |
| scale | modules build | 4.03x | ≤ 5x | PASS | hashes 928453 → 3745598 (4.03x, limit 5.00x) |
| scale | use-names check | 4.09x | ≤ 5x | PASS | hashes 158312 → 647195 (4.09x, limit 5.00x) |
| scale | use-names fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 36000 → 144000 (4.00x, limit 5.00x) |
| scale | use-names build | 4.05x | ≤ 5x | PASS | hashes 451892 → 1830719 (4.05x, limit 5.00x) |
| scale | generic-fns check | 4.10x | ≤ 5x | PASS | hashes 222648 → 913045 (4.10x, limit 5.00x) |
| scale | generic-fns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 41500 → 166000 (4.00x, limit 5.00x) |
| scale | generic-fns build | 4.04x | ≤ 5x | PASS | hashes 769060 → 3105643 (4.04x, limit 5.00x) |
| scale | generic-params check | 4.01x | ≤ 5x | PASS | hashes 8940 → 35806 (4.01x, limit 5.00x) |
| scale | generic-params fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 1800 → 7200 (4.00x, limit 5.00x) |
| scale | generic-params build | 4.00x | ≤ 5x | PASS | scope_probes 500 → 2000 (4.00x, limit 5.00x) |
| scale | param-bounds check | 4.07x | ≤ 5x | PASS | hashes 39722 → 161483 (4.07x, limit 5.00x) |
| scale | param-bounds fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 7100 → 28400 (4.00x, limit 5.00x) |
| scale | param-bounds build | 4.05x | ≤ 5x | PASS | hashes 50968 → 206464 (4.05x, limit 5.00x) |
| scale | type-defaults check | 4.00x | ≤ 5x | PASS | hashes 932149 → 3731276 (4.00x, limit 5.00x) |
| scale | type-defaults fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 118000 → 472000 (4.00x, limit 5.00x) |
| scale | type-defaults build | 4.01x | ≤ 5x | PASS | hashes 1762163 → 7068969 (4.01x, limit 5.00x) |
| scale | alias-chain check | 4.00x | ≤ 5x | PASS | type_nodes 2999 → 11999 (4.00x, limit 5.00x) |
| scale | alias-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 9200 → 36800 (4.00x, limit 5.00x) |
| scale | alias-chain build | 4.00x | ≤ 5x | PASS | type_nodes 2999 → 11999 (4.00x, limit 5.00x) |
| scale | row-chain check | 4.08x | ≤ 5x | PASS | hashes 171595 → 700233 (4.08x, limit 5.00x) |
| scale | row-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 35000 → 140000 (4.00x, limit 5.00x) |
| scale | row-chain build | 4.05x | ≤ 5x | PASS | hashes 508334 → 2058813 (4.05x, limit 5.00x) |
| scale | row-traits check | 4.00x | ≤ 5x | PASS | scope_probes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | row-traits fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 7400 → 29600 (4.00x, limit 5.00x) |
| scale | row-traits build | 4.00x | ≤ 5x | PASS | scope_probes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | closures check | 4.03x | ≤ 5x | PASS | hashes 137155 → 552311 (4.03x, limit 5.00x) |
| scale | closures fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 28000 → 112000 (4.00x, limit 5.00x) |
| scale | closures build | 4.01x | ≤ 5x | PASS | hashes 678459 → 2721306 (4.01x, limit 5.00x) |
| scale | generic-local-fns check | 4.08x | ≤ 5x | PASS | hashes 190998 → 779941 (4.08x, limit 5.00x) |
| scale | generic-local-fns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 42000 → 168000 (4.00x, limit 5.00x) |
| scale | generic-local-fns build | 4.02x | ≤ 5x | PASS | hashes 975540 → 3925617 (4.02x, limit 5.00x) |
| scale | let-statements check | 4.14x | ≤ 5x | PASS | hashes 30768 → 127261 (4.14x, limit 5.00x) |
| scale | let-statements fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 20000 → 80000 (4.00x, limit 5.00x) |
| scale | let-statements build | 4.11x | ≤ 5x | PASS | hashes 247186 → 1016757 (4.11x, limit 5.00x) |
| scale | matches check | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | matches fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 47000 → 188000 (4.00x, limit 5.00x) |
| scale | matches build | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | enum-arms check | 4.25x | ≤ 5x | PASS | hashes 50211 → 213388 (4.25x, limit 5.00x) |
| scale | enum-arms fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 22500 → 90000 (4.00x, limit 5.00x) |
| scale | enum-arms build | 4.06x | ≤ 5x | PASS | hashes 186669 → 758389 (4.06x, limit 5.00x) |
| scale | tuple-patterns check | 4.06x | ≤ 5x | PASS | hashes 92879 → 377149 (4.06x, limit 5.00x) |
| scale | tuple-patterns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 27500 → 110000 (4.00x, limit 5.00x) |
| scale | tuple-patterns build | 4.01x | ≤ 5x | PASS | hashes 381474 → 1529013 (4.01x, limit 5.00x) |
| scale | range-patterns check | 4.07x | ≤ 5x | PASS | hashes 208503 → 849387 (4.07x, limit 5.00x) |
| scale | range-patterns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 59000 → 236000 (4.00x, limit 5.00x) |
| scale | range-patterns build | 4.03x | ≤ 5x | PASS | hashes 735279 → 2965442 (4.03x, limit 5.00x) |
| scale | wide-struct check | 4.14x | ≤ 5x | PASS | hashes 43291 → 179138 (4.14x, limit 5.00x) |
| scale | wide-struct fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 27000 → 108000 (4.00x, limit 5.00x) |
| scale | wide-struct build | 4.02x | ≤ 5x | PASS | hashes 215051 → 864884 (4.02x, limit 5.00x) |
| scale | call-args check | 4.00x | ≤ 5x | PASS | type_nodes 400 → 1600 (4.00x, limit 5.00x) |
| scale | call-args fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 400 → 1600 (4.00x, limit 5.00x) |
| scale | call-args build | 4.00x | ≤ 5x | PASS | lexed_bytes 400 → 1600 (4.00x, limit 5.00x) |
| scale | binary-chain check | 4.00x | ≤ 5x | PASS | lexed_bytes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | binary-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | binary-chain build | 4.01x | ≤ 5x | PASS | use_facts 6488 → 25988 (4.01x, limit 5.00x) |
| scale | interpolation check | 4.00x | ≤ 5x | PASS | lexed_bytes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | interpolation fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | interpolation build | 4.08x | ≤ 5x | PASS | hashes 753406 → 3073746 (4.08x, limit 5.00x) |
| scale | list-literal check | 4.00x | ≤ 5x | PASS | hashes 68367 → 273505 (4.00x, limit 5.00x) |
| scale | list-literal fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 6000 → 24000 (4.00x, limit 5.00x) |
| scale | list-literal build | 4.00x | ≤ 5x | PASS | hashes 367842 → 1471804 (4.00x, limit 5.00x) |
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
| scale | option-nest check | 4.19x | ≤ 5x | PASS | hashes 1813 → 7592 (4.19x, limit 5.00x) |
| scale | option-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | option-nest build | 4.11x | ≤ 5x | PASS | hashes 10253 → 42103 (4.11x, limit 5.00x) |
| scale | list-type-nest check | 4.11x | ≤ 5x | PASS | hashes 5953 → 24450 (4.11x, limit 5.00x) |
| scale | list-type-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | list-type-nest build | 4.05x | ≤ 5x | PASS | allocs 239982 → 971574 (4.05x, limit 5.00x) |
| scale | generic-nest check | 4.30x | ≤ 5x | PASS | hashes 1139 → 4903 (4.30x, limit 5.00x) |
| scale | generic-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-nest build | 4.14x | ≤ 5x | PASS | hashes 5844 → 24201 (4.14x, limit 5.00x) |
| scale | paren-nest check | 3.71x | ≤ 5x | PASS | allocs 375 → 1392 (3.71x, limit 5.00x) |
| scale | paren-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | paren-nest build | 4.18x | ≤ 5x | PASS | hashes 739 → 3087 (4.18x, limit 5.00x) |
| scale | arith-nest check | 4.00x | ≤ 5x | PASS | hashes 395 → 1580 (4.00x, limit 5.00x) |
| scale | arith-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | arith-nest build | 4.04x | ≤ 5x | PASS | use_facts 1028 → 4148 (4.04x, limit 5.00x) |
| scale | bool-nest check | 3.95x | ≤ 5x | PASS | hashes 361 → 1425 (3.95x, limit 5.00x) |
| scale | bool-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | bool-nest build | 4.18x | ≤ 5x | PASS | hashes 2557 → 10684 (4.18x, limit 5.00x) |
| scale | bit-nest check | 4.00x | ≤ 5x | PASS | lexed_bytes 512 → 2048 (4.00x, limit 5.00x) |
| scale | bit-nest fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 512 → 2048 (4.00x, limit 5.00x) |
| scale | bit-nest build | 4.02x | ≤ 5x | PASS | use_facts 1860 → 7476 (4.02x, limit 5.00x) |
| scale | tuple-nest check | 4.04x | ≤ 5x | PASS | hashes 2034 → 8224 (4.04x, limit 5.00x) |
| scale | tuple-nest fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 336 → 1344 (4.00x, limit 5.00x) |
| scale | tuple-nest build | 4.00x | ≤ 5x | PASS | lexed_bytes 336 → 1344 (4.00x, limit 5.00x) |
| scale | tuple-nest-string check | 4.02x | ≤ 5x | PASS | hashes 2053 → 8245 (4.02x, limit 5.00x) |
| scale | tuple-nest-string fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 384 → 1536 (4.00x, limit 5.00x) |
| scale | tuple-nest-string build | 4.31x | ≤ 5x | PASS | control 406 → 1750 (4.31x, limit 5.00x) |
| scale | if-expr-nest check | 3.75x | ≤ 5x | PASS | hashes 352 → 1319 (3.75x, limit 5.00x) |
| scale | if-expr-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | if-expr-nest build | 3.88x | ≤ 5x | PASS | use_facts 667 → 2587 (3.88x, limit 5.00x) |
| scale | call-nest check | 3.82x | ≤ 5x | PASS | hashes 478 → 1826 (3.82x, limit 5.00x) |
| scale | call-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | call-nest build | 3.09x | ≤ 5x | PASS | hashes 3343 → 10341 (3.09x, limit 5.00x) |
| scale | index-nest check | 4.04x | ≤ 5x | PASS | hashes 3679 → 14880 (4.04x, limit 5.00x) |
| scale | index-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | index-nest build | 4.02x | ≤ 5x | PASS | hashes 15782 → 63385 (4.02x, limit 5.00x) |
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
| fixit-safety | fix-its that add no error | 100.0% | ≥ 100.0% | PASS | 48 of 48 alternatives safe, 48 clean |
| fmt | hd fmt, 10k lines | 19 ms | ≤ 200 ms | PASS | Timing change ≤10%: noise. |
| fmt | second hd fmt changes nothing | no change | idempotent | PASS |  |
| check-cost | checked run time / unchecked run time | 2.27x | ≤ 1.30x | FAIL | median of 7 interleaved paired ratios; checked 261 ms, unchecked 116 ms |
| dev-speed | geomean dev / optimized | 2.29x | ≤ 4.00x | PASS | fib 1.00x (dev minus optimized 0.00 ms/run), sum 4.05x (dev minus optimized 14.97 ms/run), string-build 3.44x (dev minus optimized 7.80 ms/run), map 2.56x (dev minus optimized 6.10 ms/run), sort 1.77x (dev minus optimized 5.17 ms/run) |
| dev-speed | worst case dev / optimized | 4.05x | ≤ 10.00x | PASS | sum |
| proptest-perf | property cases per second | 122k/s | ≥ 100k/s | PASS | 6000 extra cases took 49 ms; hd test, median of 3 |
| proptest-perf | time to shrink a known failure | 2.0 ms | ≤ 1000 ms | PASS | seed 7, minimum price 1000, shrink=500 minus shrink=0, median of 3 |
| unit-test-perf | 1,000 unit tests, warm | 37 ms | ≤ 1000 ms | PASS |  |
| unit-test-perf | overhead per unit test | 27 µs | ≤ 1000 µs | PASS | 0 selected: 4.0 ms, 100 tests: 12 ms |
| integration-test-perf | setup per integration test program | 1.1 ms | ≤ 20 ms | PASS | 0, 2, 10: 10.0, 16.0, 22.0 ms. Fitted startup 11.7 ms. Timing change ≤10%: noise. |
| integration-test-perf | cost per doc test | 4.0 ms | ≤ 20 ms | PASS | 0, 2, 10: 10.0, 17.0, 50.0 ms. Fitted startup 9.5 ms. Timing change ≤10%: noise. |

## Pillar 2

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| resources | warm check, 10k lines: CPU time | 0.0 ms | ≤ 200 ms | PASS |  |
| resources | warm check, 10k lines: peak RSS | 27.9 MB | ≤ 50.0 MB | PASS |  |
| resources | check, small, cold | 0.16 CPU-s, 102.4 MB | completes ≤ 30 s | PASS | wall 105 ms |
| resources | check, small, warm | 0.00 CPU-s, 26.0 MB | completes ≤ 30 s | PASS | wall 6.0 ms |
| resources | test, small, cold | 1.00 CPU-s, 171.3 MB | completes ≤ 30 s | PASS | wall 540 ms |
| resources | test, small, warm | 0.01 CPU-s, 46.4 MB | completes ≤ 30 s | PASS | wall 14 ms |
| resources | build, small, cold | 0.93 CPU-s, 168.0 MB | completes ≤ 30 s | PASS | wall 501 ms |
| resources | build, small, warm | 0.00 CPU-s, 28.0 MB | completes ≤ 30 s | PASS | wall 6.0 ms |
| resources | check, 10k, cold | 0.33 CPU-s, 116.2 MB | completes ≤ 30 s | PASS | wall 189 ms |
| resources | check, 10k, warm | 0.00 CPU-s, 27.9 MB | completes ≤ 30 s | PASS | wall 6.0 ms |
| resources | test, 10k, cold | 1.57 CPU-s, 229.6 MB | completes ≤ 30 s | PASS | wall 900 ms |
| resources | test, 10k, warm | 0.04 CPU-s, 62.6 MB | completes ≤ 30 s | PASS | wall 30 ms |
| resources | build, 10k, cold | 1.39 CPU-s, 228.5 MB | completes ≤ 30 s | PASS | wall 776 ms |
| resources | build, 10k, warm | 0.00 CPU-s, 29.5 MB | completes ≤ 30 s | PASS | wall 7.0 ms |
| resources | check, 50k, cold | 1.16 CPU-s, 195.8 MB | completes ≤ 150 s | PASS | wall 611 ms |
| resources | check, 50k, warm | 0.00 CPU-s, 33.8 MB | completes ≤ 150 s | PASS | wall 10 ms |
| resources | test, 50k, cold | 4.13 CPU-s, 452.2 MB | completes ≤ 150 s | PASS | wall 2461 ms |
| resources | test, 50k, warm | 0.17 CPU-s, 120.2 MB | completes ≤ 150 s | PASS | wall 100 ms |
| resources | build, 50k, cold | 3.48 CPU-s, 465.2 MB | completes ≤ 150 s | PASS | wall 1991 ms |
| resources | build, 50k, warm | 0.01 CPU-s, 37.9 MB | completes ≤ 150 s | PASS | wall 14 ms |
| resources | check --tests, num-hd, 2 workers, cold | 686 ms, 126.4 MB | completes ≤ 150 s | PASS | wall and peak RSS, median of 3 Timing change ≤10%: noise. |
| resources | check --tests, num-hd, 2 workers, warm | 12 ms, 21.5 MB | completes ≤ 150 s | PASS | wall and peak RSS, median of 3 Timing change ≤10%: noise. |
| resources | check --tests, num-hd, 2 workers, edit | 146 ms, 98.5 MB | completes ≤ 150 s | PASS | wall and peak RSS, median of 3 Timing change ≤10%: noise. |
| long-session | RSS growth, REPL inputs 100 to 1000 | - | weekly | N/A | scheduled weekly on Sunday at 00 UTC |
| startup | hd --version: wall time | 2.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: CPU time | 1.0 ms | ≤ 20 ms | PASS | CPU per launch including shell overhead, 20 sequential invocations |
| startup | hd --version: peak RSS | 10.1 MB | ≤ 10.0 MB | FAIL | peak resident set including shared pages |
| startup | hd check empty.hd, just written: wall time | 3.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: CPU time | 2.0 ms | ≤ 20 ms | PASS | CPU per launch including shell overhead, 20 sequential invocations |
| startup | hd check empty.hd, just written: peak RSS | 18.4 MB | ≤ 10.0 MB | FAIL | peak resident set including shared pages |
| startup | hd check empty.hd, settled: wall time | 3.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: CPU time | 2.0 ms | ≤ 20 ms | PASS | CPU per launch including shell overhead, 20 sequential invocations |
| startup | hd check empty.hd, settled: peak RSS | 16.2 MB | ≤ 10.0 MB | FAIL | peak resident set including shared pages |
| concurrency | same edits, p95 latency at N = 4 vs N = 1 | 1.83x | ≤ 1.50x | FAIL | same edits, 4 logical CPUs, p95 55 ms vs solo 30 ms, 71/s, CPU/completion 25 ms |
| concurrency | same edits, p95 latency at N = 16 vs N = 1 | 6.87x | ≤ 6.00x | FAIL | same edits, 4 logical CPUs, p95 206 ms vs solo 30 ms, 78/s, CPU/completion 33 ms |
| concurrency | distinct edits, p95 latency at N = 4 vs N = 1 | 2.17x | ≤ 1.50x | FAIL | distinct edits, 4 logical CPUs, p95 65 ms vs solo 30 ms, 62/s, CPU/completion 35 ms |
| concurrency | distinct edits, p95 latency at N = 16 vs N = 1 | 7.57x | ≤ 6.00x | FAIL | distinct edits, 4 logical CPUs, p95 227 ms vs solo 30 ms, 70/s, CPU/completion 39 ms |
| disk | artifacts per worktree | 17895 B | ≤ 10.0 MB | PASS | 10 files, shared 14789719 B. Four trees: private 71580 B, shared 15858546 B, shared growth 1068827 B |
| disk | toolchain, once per machine | 42.5 MB | recorded, no target | PASS | toolchain files: /home/runner/work/hd-lang/hd-lang/target/dist/hd |
| parallel-speedup | speedup, 50k lines, 4 threads on 2 cores vs 1 | 2.31x | ≥ 1.20x | PASS | by --jobs |
| cache-contention | dependency cache, 8 concurrent fetches: no corruption | intact | no corruption | PASS |  |
| cache-contention | dependency cache, 8 concurrent fetches: fetched once | 360 B | one fetch | PASS | one check 360 pack bytes, 2 connections. Parallel: 2 connections |
| cache-contention | compilation cache, 8 concurrent checks: no corruption | intact | no corruption | PASS |  |
| cache-contention | compilation cache, 8 concurrent checks: modules checked | 9 | one cold check, zero warm | PASS | one cold check: 9.0 modules. Eight warm checks: 0.0. |
| cache-growth | cache size after 100 edits, cap 5 MB | 4.5 MB | ≤ 5.0 MB | PASS | cap set by HD_CACHE_MAX_SIZE |
| io-per-check | source files read, warm check after one edit | 1 | ≤ 1 | PASS | 80 stat'ed; 79 source files; edited src/m039.hd |
| fetch-dedup | connections to the remote, 4 worktrees | 2 | = the first worktree's | PASS | first tree 2 connections, 360 pack bytes. Four trees 360 pack bytes. |

## Pillar 3

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| runtime | sieve: Wasmtime / go | 1.04x | ≤ 1.50x | PASS | validated output, median of 3 fresh processes, hd 155 ms, go 149 ms. Sampled 2 of 24 matched workloads. |
| runtime | sieve: Wasmtime / rust | 1.14x | ≤ 1.50x | PASS | validated output, median of 3 fresh processes, hd 155 ms, rust 136 ms. Sampled 2 of 24 matched workloads. |
| runtime | kostya-matmul: Wasmtime / go | 1.65x | ≤ 1.50x | FAIL | validated output, median of 3 fresh processes, hd 241 ms, go 146 ms. Sampled 2 of 24 matched workloads. |
| runtime | kostya-matmul: Wasmtime / rust | 1.79x | ≤ 1.50x | FAIL | validated output, median of 3 fresh processes, hd 241 ms, rust 135 ms. Sampled 2 of 24 matched workloads. |
| allocations | guest allocator calls per iteration | unknown | zero in loops, at most one in a chain | N/A | requires checked audit runtime event counters |
| size-startup-heap | tiny program, release Wasm size | 4887 B | ≤ 2048 B | FAIL | benchmarks: fib 4736 B, sum 4566 B, string-build 7722 B, map 8042 B, sort 12221 B |
| size-startup-heap | tiny program, start to first output | 2.0 ms | ≤ 5.0 ms | PASS | release build, run as hd FILE.cwasm |
| size-startup-heap | peak RSS above baseline, map: hd / Node | 0.46x | ≤ 2.00x | PASS | process RSS above empty program: hd 6.7 MB, Node 14.5 MB. Guest heap unavailable. |
| size-startup-heap | peak RSS above baseline, string-build: hd / Node | 0.10x | ≤ 2.00x | PASS | process RSS above empty program: hd 2.0 MB, Node 20.3 MB. Guest heap unavailable. |
| host-call-overhead | Console println, per call | 1.1 µs | ≤ 1.0 µs | FAIL | 100000 calls including I/O, less baseline; release build, run as hd FILE.cwasm |
| host-call-overhead | Fs read_text!, per call | 2.9 µs | ≤ 10 µs | PASS | 10000 calls including I/O, less baseline; release build, run as hd FILE.cwasm Timing change ≤10%: noise. |
| host-call-overhead | serde boundary (list_dir!), per call | 6.8 µs | ≤ 5.0 µs | FAIL | 10000 calls including I/O, less baseline; release build, run as hd FILE.cwasm Timing change ≤10%: noise. |
| suspension-overhead | await of a ready value, per await | noise | ≤ 100 ns | N/A | no positive median difference from the empty loop |
| suspension-overhead | all! of two ready tasks, throughput | 21.1M/s | ≥ 1.0M/s | PASS | 95 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | race! of two ready tasks, throughput | 14.3M/s | ≥ 1.0M/s | PASS | 140 ns per iteration; release build, run as hd FILE.cwasm |
| serde-throughput | JSON encode, hd / Node MB/s | 0.38x | ≥ 0.50x | FAIL | 7 paired ratios, p25 0.38x, p75 0.38x; hd 273 MB/s (45488 B document), Node 719 MB/s; HD work 400 ms over 2520 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| serde-throughput | JSON decode, hd / Node MB/s | 0.55x | ≥ 0.50x | PASS | 7 paired ratios, p25 0.54x, p75 0.55x; hd 150 MB/s (45488 B document), Node 272 MB/s; HD work 487 ms over 1680 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | string build, hd / Node MB/s | 7.46x | ≥ 0.50x | PASS | 7 paired ratios, p25 7.42x, p75 7.72x; hd 1530 MB/s (1088890 B document), Node 204 MB/s; HD work 380 ms over 560 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | split, hd / Node MB/s | 1.94x | ≥ 0.50x | PASS | 7 paired ratios, p25 1.94x, p75 1.95x; hd 850 MB/s (1088890 B document), Node 437 MB/s; HD work 440 ms over 360 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | regex find_all, hd / Node MB/s | 1.07x | ≥ 0.50x | PASS | 7 paired ratios, p25 1.05x, p75 1.08x; hd 140 MB/s (1088890 B document), Node 132 MB/s; HD work 407 ms over 55 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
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
- [2026-12-12T13](daily/2026-12-12T13.json)
