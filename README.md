# Daily goal metrics

Finished: 2026-12-24T04:39:40.366Z. Commit: cd2222bc8d105e65b2722868668c4a99f7d2141b.
Machine: ubuntu-latest, 4 CPUs (AMD EPYC 9V74 80-Core Processor).
Compiler: target/dist/hd.

299 passed, 17 failed, 13 n/a.

Timing movements of 10% or less are flagged as noise, not regressions.

## Changed since the previous run

- edit-latency: p95 check after a body edit: pass 34 ms → pass 30 ms
- pathological: deep-parens: time at 4x: pass 27 ms → pass 30 ms
- pathological: question-chain: time at 4x: pass 32 ms → pass 37 ms
- fmt: hd fmt, 10k lines: pass 23 ms → pass 26 ms
- resources: warm check, 10k lines: peak RSS: pass 25.0 MB → pass 27.6 MB
- resources: check --tests, num-hd, 2 workers, warm: pass 16 ms, 28.3 MB → pass 20 ms, 28.6 MB
- startup: hd check empty.hd, just written: wall time: pass 4.0 ms → pass 3.0 ms
- concurrency: same edits, p95 latency at N = 4 vs N = 1: fail 1.79x → fail 2.00x
- proptest-perf: property cases per second: fail 91k/s → pass 111k/s
- proptest-perf: time to shrink a known failure: pass 2.0 ms → pass 1.0 ms
- integration-test-perf: cost per doc test: pass 4.2 ms → pass 3.6 ms
- size-startup-heap: tiny program, start to first output: pass 3.0 ms → pass 2.0 ms
- host-call-overhead: Console println, per call: fail 2.9 µs → fail 3.3 µs
- conformance: node and wasmtime pass rate, known failures excluded: n/a unknown → pass 100.0%
- conformance: checked pass rate, known failures excluded: n/a unknown → pass 100.0%
- conformance: optimized pass rate, known failures excluded: n/a unknown → pass 100.0%
- conformance: checked optimized pass rate, known failures excluded: n/a unknown → pass 100.0%
- conformance: CLI pass rate, known failures excluded: n/a unknown → pass 100.0%

## Pillar 1

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| edit-latency | p50 check after a body edit | 28 ms | ≤ 50 ms | PASS | body edits in order (ms): 28, 28, 28, 30, 29, 28, 28, 28, 30, 28, 28, 28, 29, 28, 30, 28, 29, 33, 30, 29 Timing change ≤10%: noise. |
| edit-latency | p95 check after a body edit | 30 ms | ≤ 200 ms | PASS | body edits in order (ms): 28, 28, 28, 30, 29, 28, 28, 28, 30, 28, 28, 28, 29, 28, 30, 28, 29, 33, 30, 29 |
| edit-latency | p50 check after a signature edit | 39 ms | ≤ 50 ms | PASS | signature edits in order (ms): 47, 51, 50, 51, 47, 47, 41, 39, 38, 42, 42, 36, 39, 39, 36, 36, 36, 38, 36, 38 Timing change ≤10%: noise. |
| edit-latency | p95 check after a signature edit | 51 ms | ≤ 200 ms | PASS | signature edits in order (ms): 47, 51, 50, 51, 47, 47, 41, 39, 38, 42, 42, 36, 39, 39, 36, 36, 36, 38, 36, 38 Timing change ≤10%: noise. |
| cold-check | median cold check, 10k lines | 189 ms | ≤ 1000 ms | PASS | Timing change ≤10%: noise. |
| build-latency | num-hd dev cold | 1869 ms | successful completion | PASS | bench executable, two workers, wall time Timing change ≤10%: noise. |
| build-latency | num-hd dev warm | 7 ms | successful completion | PASS | bench executable, two workers, wall time |
| build-latency | num-hd dev edit | 297 ms | successful completion | PASS | bench executable, two workers, wall time Timing change ≤10%: noise. |
| test-latency | median edit-then-test | 90 ms | ≤ 300 ms | PASS | Timing change ≤10%: noise. |
| test-latency | num-hd dev cold | 24481 ms | successful completion | PASS | full workspace, 262 passed, two workers, wall time including execution Timing change ≤10%: noise. |
| test-latency | num-hd dev warm | 9313 ms | successful completion | PASS | full workspace, 262 passed, two workers, wall time including execution Timing change ≤10%: noise. |
| test-latency | num-hd dev edit | 10183 ms | successful completion | PASS | full workspace, 262 passed, two workers, wall time including execution Timing change ≤10%: noise. |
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
| pathological | overlapping-from: time at 4x | 52 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | overlapping-from: peak RSS at 4x | 79.2 MB | ≤ 200.0 MB | PASS |  |
| pathological | overlapping-from: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 41.0 → 52.0 ms, start-up 29.0 ms |
| pathological | deep-blocks: time at 4x | 27 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | deep-blocks: peak RSS at 4x | 70.8 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-blocks: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 27.0 → 27.0 ms, start-up 29.0 ms |
| pathological | deep-parens: time at 4x | 30 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-parens: peak RSS at 4x | 68.2 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-parens: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 29.0 → 30.0 ms, start-up 29.0 ms |
| pathological | method-chain: time at 4x | 35 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | method-chain: peak RSS at 4x | 66.8 MB | ≤ 200.0 MB | PASS |  |
| pathological | method-chain: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 33.0 → 35.0 ms, start-up 29.0 ms |
| pathological | iterator-chain: time at 4x | 37 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | iterator-chain: peak RSS at 4x | 68.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | iterator-chain: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 33.0 → 37.0 ms, start-up 29.0 ms |
| pathological | wide-list-literal: time at 4x | 120 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | wide-list-literal: peak RSS at 4x | 101.2 MB | ≤ 200.0 MB | PASS |  |
| pathological | wide-list-literal: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 71.0 → 120.0 ms, start-up 29.0 ms |
| pathological | large-enum-match: time at 4x | 34 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | large-enum-match: peak RSS at 4x | 74.8 MB | ≤ 200.0 MB | PASS |  |
| pathological | large-enum-match: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 31.0 → 34.0 ms, start-up 29.0 ms |
| pathological | deep-generic: time at 4x | 28 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | deep-generic: peak RSS at 4x | 71.0 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-generic: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 32.0 → 28.0 ms, start-up 29.0 ms |
| pathological | question-chain: time at 4x | 37 ms | ≤ 2000 ms | PASS |  |
| pathological | question-chain: peak RSS at 4x | 70.6 MB | ≤ 200.0 MB | PASS |  |
| pathological | question-chain: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 32.0 → 37.0 ms, start-up 29.0 ms |
| pathological | big-file: time at 4x | 252 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | big-file: peak RSS at 4x | 112.3 MB | ≤ 200.0 MB | PASS |  |
| pathological | big-file: growth exponent | 1.02 | ≤ 1.30 | PASS | 2x→4x; 139.0 → 252.0 ms, start-up 29.0 ms |
| scale | fn-items check | 4.10x | ≤ 5x | PASS | hashes 148517 → 608379 (4.10x, limit 5.00x) |
| scale | fn-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 24500 → 98000 (4.00x, limit 5.00x) |
| scale | fn-items build | 4.05x | ≤ 5x | PASS | hashes 442436 → 1792872 (4.05x, limit 5.00x) |
| scale | bang-chain check | 4.10x | ≤ 5x | PASS | hashes 141703 → 580336 (4.10x, limit 5.00x) |
| scale | bang-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 20500 → 82000 (4.00x, limit 5.00x) |
| scale | bang-chain build | 4.05x | ≤ 5x | PASS | hashes 436751 → 1769901 (4.05x, limit 5.00x) |
| scale | struct-items check | 4.12x | ≤ 5x | PASS | hashes 159739 → 658159 (4.12x, limit 5.00x) |
| scale | struct-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 48000 → 192000 (4.00x, limit 5.00x) |
| scale | struct-items build | 4.03x | ≤ 5x | PASS | hashes 597657 → 2408680 (4.03x, limit 5.00x) |
| scale | enum-items check | 4.08x | ≤ 5x | PASS | hashes 414762 → 1693712 (4.08x, limit 5.00x) |
| scale | enum-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 94000 → 376000 (4.00x, limit 5.00x) |
| scale | enum-items build | 4.03x | ≤ 5x | PASS | hashes 1242759 → 5011734 (4.03x, limit 5.00x) |
| scale | trait-items check | 4.03x | ≤ 5x | PASS | hashes 765874 → 3082772 (4.03x, limit 5.00x) |
| scale | trait-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 90000 → 360000 (4.00x, limit 5.00x) |
| scale | trait-items build | 4.03x | ≤ 5x | PASS | hashes 1547550 → 6232470 (4.03x, limit 5.00x) |
| scale | impl-methods check | 4.11x | ≤ 5x | PASS | hashes 238404 → 980374 (4.11x, limit 5.00x) |
| scale | impl-methods fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 34000 → 136000 (4.00x, limit 5.00x) |
| scale | impl-methods build | 4.06x | ≤ 5x | PASS | hashes 648607 → 2630384 (4.06x, limit 5.00x) |
| scale | traits-of-one-struct check | 4.06x | ≤ 5x | PASS | hashes 541847 → 2198249 (4.06x, limit 5.00x) |
| scale | traits-of-one-struct fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 58500 → 234000 (4.00x, limit 5.00x) |
| scale | traits-of-one-struct build | 4.05x | ≤ 5x | PASS | hashes 1046697 → 4237027 (4.05x, limit 5.00x) |
| scale | impls-of-one-trait check | 4.06x | ≤ 5x | PASS | hashes 483482 → 1965249 (4.06x, limit 5.00x) |
| scale | impls-of-one-trait fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 58500 → 234000 (4.00x, limit 5.00x) |
| scale | impls-of-one-trait build | 4.03x | ≤ 5x | PASS | hashes 1349194 → 5440984 (4.03x, limit 5.00x) |
| scale | operator-impls check | 4.06x | ≤ 5x | PASS | hashes 609953 → 2475092 (4.06x, limit 5.00x) |
| scale | operator-impls fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 92000 → 368000 (4.00x, limit 5.00x) |
| scale | operator-impls build | 4.04x | ≤ 5x | PASS | hashes 1365444 → 5510480 (4.04x, limit 5.00x) |
| scale | derive-items check | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | derive-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 82000 → 328000 (4.00x, limit 5.00x) |
| scale | derive-items build | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | dyn-values check | 4.05x | ≤ 5x | PASS | hashes 701198 → 2836711 (4.05x, limit 5.00x) |
| scale | dyn-values fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 62000 → 248000 (4.00x, limit 5.00x) |
| scale | dyn-values build | 4.00x | ≤ 5x | PASS | scope_probes 10500 → 42000 (4.00x, limit 5.00x) |
| scale | consts check | 4.18x | ≤ 5x | PASS | hashes 40662 → 170110 (4.18x, limit 5.00x) |
| scale | consts fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | consts build | 4.04x | ≤ 5x | PASS | hashes 202150 → 815688 (4.04x, limit 5.00x) |
| scale | local-items check | 4.05x | ≤ 5x | PASS | hashes 451109 → 1828940 (4.05x, limit 5.00x) |
| scale | local-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 79500 → 318000 (4.00x, limit 5.00x) |
| scale | local-items build | 4.03x | ≤ 5x | PASS | hashes 1198888 → 4830827 (4.03x, limit 5.00x) |
| scale | syntax-items check | 4.00x | ≤ 5x | PASS | item_body_checks 1900 → 7600 (4.00x, limit 5.00x) |
| scale | syntax-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 321000 → 1284000 (4.00x, limit 5.00x) |
| scale | syntax-items build | 4.00x | ≤ 5x | PASS | item_body_checks 1900 → 7600 (4.00x, limit 5.00x) |
| scale | struct-chain check | 4.14x | ≤ 5x | PASS | hashes 103914 → 429929 (4.14x, limit 5.00x) |
| scale | struct-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 21000 → 84000 (4.00x, limit 5.00x) |
| scale | struct-chain-values check | 4.07x | ≤ 5x | PASS | hashes 86506 → 351739 (4.07x, limit 5.00x) |
| scale | struct-chain-values fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | struct-chain-values build | 4.00x | ≤ 5x | PASS | scope_probes 3400 → 13600 (4.00x, limit 5.00x) |
| scale | modules check | 4.03x | ≤ 5x | PASS | hashes 625010 → 2520695 (4.03x, limit 5.00x) |
| scale | modules fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 36000 → 144000 (4.00x, limit 5.00x) |
| scale | modules build | 4.03x | ≤ 5x | PASS | hashes 929335 → 3746479 (4.03x, limit 5.00x) |
| scale | use-names check | 4.09x | ≤ 5x | PASS | hashes 158312 → 646859 (4.09x, limit 5.00x) |
| scale | use-names fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 36000 → 144000 (4.00x, limit 5.00x) |
| scale | use-names build | 4.05x | ≤ 5x | PASS | hashes 452770 → 1831494 (4.05x, limit 5.00x) |
| scale | generic-fns check | 4.10x | ≤ 5x | PASS | hashes 222536 → 913047 (4.10x, limit 5.00x) |
| scale | generic-fns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 41500 → 166000 (4.00x, limit 5.00x) |
| scale | generic-fns build | 4.04x | ≤ 5x | PASS | hashes 769825 → 3106525 (4.04x, limit 5.00x) |
| scale | generic-params check | 4.01x | ≤ 5x | PASS | hashes 8940 → 35806 (4.01x, limit 5.00x) |
| scale | generic-params fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 1800 → 7200 (4.00x, limit 5.00x) |
| scale | generic-params build | 4.00x | ≤ 5x | PASS | scope_probes 500 → 2000 (4.00x, limit 5.00x) |
| scale | param-bounds check | 4.07x | ≤ 5x | PASS | hashes 39722 → 161483 (4.07x, limit 5.00x) |
| scale | param-bounds fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 7100 → 28400 (4.00x, limit 5.00x) |
| scale | param-bounds build | 4.05x | ≤ 5x | PASS | hashes 50960 → 206457 (4.05x, limit 5.00x) |
| scale | type-defaults check | 4.00x | ≤ 5x | PASS | allocs 579606 → 2320343 (4.00x, limit 5.00x) |
| scale | type-defaults fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 118000 → 472000 (4.00x, limit 5.00x) |
| scale | type-defaults build | 4.01x | ≤ 5x | PASS | hashes 1762951 → 7069859 (4.01x, limit 5.00x) |
| scale | alias-chain check | 4.00x | ≤ 5x | PASS | type_nodes 2999 → 11999 (4.00x, limit 5.00x) |
| scale | alias-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 9200 → 36800 (4.00x, limit 5.00x) |
| scale | alias-chain build | 4.00x | ≤ 5x | PASS | type_nodes 2999 → 11999 (4.00x, limit 5.00x) |
| scale | row-chain check | 4.08x | ≤ 5x | PASS | hashes 171595 → 700122 (4.08x, limit 5.00x) |
| scale | row-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 35000 → 140000 (4.00x, limit 5.00x) |
| scale | row-chain build | 4.04x | ≤ 5x | PASS | hashes 509343 → 2059565 (4.04x, limit 5.00x) |
| scale | row-traits check | 4.00x | ≤ 5x | PASS | scope_probes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | row-traits fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 7400 → 29600 (4.00x, limit 5.00x) |
| scale | row-traits build | 4.00x | ≤ 5x | PASS | scope_probes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | closures check | 4.03x | ≤ 5x | PASS | hashes 136155 → 548131 (4.03x, limit 5.00x) |
| scale | closures fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 28000 → 112000 (4.00x, limit 5.00x) |
| scale | closures build | 4.01x | ≤ 5x | PASS | hashes 677484 → 2717262 (4.01x, limit 5.00x) |
| scale | generic-local-fns check | 4.08x | ≤ 5x | PASS | hashes 190998 → 779492 (4.08x, limit 5.00x) |
| scale | generic-local-fns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 42000 → 168000 (4.00x, limit 5.00x) |
| scale | generic-local-fns build | 4.02x | ≤ 5x | PASS | hashes 975578 → 3925646 (4.02x, limit 5.00x) |
| scale | let-statements check | 4.13x | ≤ 5x | PASS | hashes 30768 → 127037 (4.13x, limit 5.00x) |
| scale | let-statements fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 20000 → 80000 (4.00x, limit 5.00x) |
| scale | let-statements build | 4.11x | ≤ 5x | PASS | hashes 247080 → 1016543 (4.11x, limit 5.00x) |
| scale | matches check | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | matches fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 47000 → 188000 (4.00x, limit 5.00x) |
| scale | matches build | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | enum-arms check | 4.25x | ≤ 5x | PASS | hashes 50211 → 213163 (4.25x, limit 5.00x) |
| scale | enum-arms fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 22500 → 90000 (4.00x, limit 5.00x) |
| scale | enum-arms build | 4.06x | ≤ 5x | PASS | hashes 186669 → 758511 (4.06x, limit 5.00x) |
| scale | tuple-patterns check | 4.07x | ≤ 5x | PASS | hashes 92767 → 377149 (4.07x, limit 5.00x) |
| scale | tuple-patterns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 27500 → 110000 (4.00x, limit 5.00x) |
| scale | tuple-patterns build | 4.01x | ≤ 5x | PASS | hashes 381369 → 1529016 (4.01x, limit 5.00x) |
| scale | range-patterns check | 4.07x | ≤ 5x | PASS | hashes 208503 → 849052 (4.07x, limit 5.00x) |
| scale | range-patterns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 59000 → 236000 (4.00x, limit 5.00x) |
| scale | range-patterns build | 4.03x | ≤ 5x | PASS | hashes 736052 → 2966194 (4.03x, limit 5.00x) |
| scale | wide-struct check | 4.13x | ≤ 5x | PASS | hashes 43291 → 178914 (4.13x, limit 5.00x) |
| scale | wide-struct fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 27000 → 108000 (4.00x, limit 5.00x) |
| scale | wide-struct build | 4.02x | ≤ 5x | PASS | hashes 215039 → 864667 (4.02x, limit 5.00x) |
| scale | call-args check | 4.00x | ≤ 5x | PASS | type_nodes 400 → 1600 (4.00x, limit 5.00x) |
| scale | call-args fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 400 → 1600 (4.00x, limit 5.00x) |
| scale | call-args build | 4.00x | ≤ 5x | PASS | lexed_bytes 400 → 1600 (4.00x, limit 5.00x) |
| scale | binary-chain check | 4.00x | ≤ 5x | PASS | lexed_bytes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | binary-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | binary-chain build | 4.01x | ≤ 5x | PASS | use_facts 6488 → 25988 (4.01x, limit 5.00x) |
| scale | interpolation check | 4.00x | ≤ 5x | PASS | lexed_bytes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | interpolation fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | interpolation build | 4.08x | ≤ 5x | PASS | hashes 753408 → 3073748 (4.08x, limit 5.00x) |
| scale | list-literal check | 4.00x | ≤ 5x | PASS | hashes 68367 → 273505 (4.00x, limit 5.00x) |
| scale | list-literal fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 6000 → 24000 (4.00x, limit 5.00x) |
| scale | list-literal build | 4.00x | ≤ 5x | PASS | hashes 367842 → 1471808 (4.00x, limit 5.00x) |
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
| scale | option-nest build | 4.11x | ≤ 5x | PASS | hashes 10249 → 42102 (4.11x, limit 5.00x) |
| scale | list-type-nest check | 4.11x | ≤ 5x | PASS | hashes 5953 → 24450 (4.11x, limit 5.00x) |
| scale | list-type-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | list-type-nest build | 4.05x | ≤ 5x | PASS | allocs 239987 → 971579 (4.05x, limit 5.00x) |
| scale | generic-nest check | 4.30x | ≤ 5x | PASS | hashes 1139 → 4903 (4.30x, limit 5.00x) |
| scale | generic-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-nest build | 4.12x | ≤ 5x | PASS | hashes 5855 → 24124 (4.12x, limit 5.00x) |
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
| scale | tuple-nest check | 4.04x | ≤ 5x | PASS | hashes 2034 → 8225 (4.04x, limit 5.00x) |
| scale | tuple-nest fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 336 → 1344 (4.00x, limit 5.00x) |
| scale | tuple-nest build | 4.00x | ≤ 5x | PASS | lexed_bytes 336 → 1344 (4.00x, limit 5.00x) |
| scale | tuple-nest-string check | 4.02x | ≤ 5x | PASS | hashes 2053 → 8245 (4.02x, limit 5.00x) |
| scale | tuple-nest-string fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 384 → 1536 (4.00x, limit 5.00x) |
| scale | tuple-nest-string build | 4.31x | ≤ 5x | PASS | control 406 → 1750 (4.31x, limit 5.00x) |
| scale | if-expr-nest check | 3.75x | ≤ 5x | PASS | hashes 352 → 1319 (3.75x, limit 5.00x) |
| scale | if-expr-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | if-expr-nest build | 3.88x | ≤ 5x | PASS | use_facts 667 → 2587 (3.88x, limit 5.00x) |
| scale | call-nest check | 3.82x | ≤ 5x | PASS | hashes 478 → 1827 (3.82x, limit 5.00x) |
| scale | call-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | call-nest build | 3.17x | ≤ 5x | PASS | hashes 3231 → 10230 (3.17x, limit 5.00x) |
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
| fmt | hd fmt, 10k lines | 26 ms | ≤ 200 ms | PASS |  |
| fmt | second hd fmt changes nothing | no change | idempotent | PASS |  |
| check-cost | checked run time / unchecked run time | 2.59x | ≤ 1.30x | FAIL | median of 7 interleaved paired ratios; checked 296 ms, unchecked 116 ms |
| dev-speed | geomean dev / optimized | 2.27x | ≤ 4.00x | PASS | fib 0.97x (dev minus optimized -0.20 ms/run), sum 2.87x (dev minus optimized 13.00 ms/run), string-build 3.40x (dev minus optimized 8.47 ms/run), map 3.28x (dev minus optimized 8.60 ms/run), sort 1.96x (dev minus optimized 6.03 ms/run) |
| dev-speed | worst case dev / optimized | 3.40x | ≤ 10.00x | PASS | string-build |
| proptest-perf | property cases per second | 111k/s | ≥ 100k/s | PASS | 6000 extra cases took 54 ms; hd test, median of 3 |
| proptest-perf | time to shrink a known failure | 1.0 ms | ≤ 1000 ms | PASS | seed 7, minimum price 1000, shrink=500 minus shrink=0, median of 3 |
| unit-test-perf | 1,000 unit tests, warm | 42 ms | ≤ 1000 ms | PASS | Timing change ≤10%: noise. |
| unit-test-perf | overhead per unit test | 33 µs | ≤ 1000 µs | PASS | 0 selected: 5.0 ms, 100 tests: 13 ms |
| integration-test-perf | setup per integration test program | 1.2 ms | ≤ 20 ms | PASS | 0, 2, 10: 10.0, 17.0, 24.0 ms. Fitted startup 12.0 ms. Timing change ≤10%: noise. |
| integration-test-perf | cost per doc test | 3.6 ms | ≤ 20 ms | PASS | 0, 2, 10: 10.0, 16.0, 46.0 ms. Fitted startup 9.4 ms. |

## Pillar 2

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| resources | warm check, 10k lines: CPU time | 0.0 ms | ≤ 200 ms | PASS |  |
| resources | warm check, 10k lines: peak RSS | 27.6 MB | ≤ 50.0 MB | PASS |  |
| resources | check, small, cold | 0.17 CPU-s, 100.3 MB | completes ≤ 30 s | PASS | wall 102 ms |
| resources | check, small, warm | 0.00 CPU-s, 25.8 MB | completes ≤ 30 s | PASS | wall 6.0 ms |
| resources | test, small, cold | 1.05 CPU-s, 174.0 MB | completes ≤ 30 s | PASS | wall 562 ms |
| resources | test, small, warm | 0.01 CPU-s, 43.8 MB | completes ≤ 30 s | PASS | wall 16 ms |
| resources | build, small, cold | 0.98 CPU-s, 170.3 MB | completes ≤ 30 s | PASS | wall 530 ms |
| resources | build, small, warm | 0.00 CPU-s, 27.4 MB | completes ≤ 30 s | PASS | wall 6.0 ms |
| resources | check, 10k, cold | 0.35 CPU-s, 115.9 MB | completes ≤ 30 s | PASS | wall 193 ms |
| resources | check, 10k, warm | 0.00 CPU-s, 27.6 MB | completes ≤ 30 s | PASS | wall 6.0 ms |
| resources | test, 10k, cold | 1.67 CPU-s, 226.6 MB | completes ≤ 30 s | PASS | wall 954 ms |
| resources | test, 10k, warm | 0.04 CPU-s, 62.3 MB | completes ≤ 30 s | PASS | wall 32 ms |
| resources | build, 10k, cold | 1.49 CPU-s, 228.0 MB | completes ≤ 30 s | PASS | wall 835 ms |
| resources | build, 10k, warm | 0.00 CPU-s, 29.6 MB | completes ≤ 30 s | PASS | wall 11 ms |
| resources | check, 50k, cold | 1.17 CPU-s, 193.3 MB | completes ≤ 150 s | PASS | wall 620 ms |
| resources | check, 50k, warm | 0.01 CPU-s, 33.5 MB | completes ≤ 150 s | PASS | wall 10 ms |
| resources | test, 50k, cold | 4.45 CPU-s, 449.3 MB | completes ≤ 150 s | PASS | wall 2698 ms |
| resources | test, 50k, warm | 0.18 CPU-s, 121.8 MB | completes ≤ 150 s | PASS | wall 104 ms |
| resources | build, 50k, cold | 3.78 CPU-s, 464.5 MB | completes ≤ 150 s | PASS | wall 2203 ms |
| resources | build, 50k, warm | 0.00 CPU-s, 37.8 MB | completes ≤ 150 s | PASS | wall 12 ms |
| resources | check --tests, num-hd, 2 workers, cold | 726 ms, 124.4 MB | completes ≤ 150 s | PASS | wall and peak RSS, median of 3 Timing change ≤10%: noise. |
| resources | check --tests, num-hd, 2 workers, warm | 20 ms, 28.6 MB | completes ≤ 150 s | PASS | wall and peak RSS, median of 3 |
| resources | check --tests, num-hd, 2 workers, edit | 159 ms, 93.6 MB | completes ≤ 150 s | PASS | wall and peak RSS, median of 3 Timing change ≤10%: noise. |
| long-session | RSS growth, REPL inputs 100 to 1000 | - | weekly | N/A | scheduled weekly on Sunday at 00 UTC |
| startup | hd --version: wall time | 3.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: CPU time | 1.5 ms | ≤ 20 ms | PASS | CPU per launch including shell overhead, 20 sequential invocations |
| startup | hd --version: peak RSS | 10.2 MB | ≤ 10.0 MB | FAIL | peak resident set including shared pages |
| startup | hd check empty.hd, just written: wall time | 3.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: CPU time | 2.5 ms | ≤ 20 ms | PASS | CPU per launch including shell overhead, 20 sequential invocations |
| startup | hd check empty.hd, just written: peak RSS | 18.5 MB | ≤ 10.0 MB | FAIL | peak resident set including shared pages |
| startup | hd check empty.hd, settled: wall time | 3.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: CPU time | 2.5 ms | ≤ 20 ms | PASS | CPU per launch including shell overhead, 20 sequential invocations |
| startup | hd check empty.hd, settled: peak RSS | 16.2 MB | ≤ 10.0 MB | FAIL | peak resident set including shared pages |
| concurrency | same edits, p95 latency at N = 4 vs N = 1 | 2.00x | ≤ 1.50x | FAIL | same edits, 4 logical CPUs, p95 60 ms vs solo 30 ms, 66/s, CPU/completion 25 ms |
| concurrency | same edits, p95 latency at N = 16 vs N = 1 | 6.63x | ≤ 6.00x | FAIL | same edits, 4 logical CPUs, p95 199 ms vs solo 30 ms, 80/s, CPU/completion 34 ms |
| concurrency | distinct edits, p95 latency at N = 4 vs N = 1 | 1.93x | ≤ 1.50x | FAIL | distinct edits, 4 logical CPUs, p95 58 ms vs solo 30 ms, 69/s, CPU/completion 33 ms |
| concurrency | distinct edits, p95 latency at N = 16 vs N = 1 | 7.47x | ≤ 6.00x | FAIL | distinct edits, 4 logical CPUs, p95 224 ms vs solo 30 ms, 71/s, CPU/completion 37 ms |
| disk | artifacts per worktree | 15166 B | ≤ 10.0 MB | PASS | 10 files, shared 14582019 B. Four trees: private 60664 B, shared 15625222 B, shared growth 1043203 B |
| disk | toolchain, once per machine | 42.0 MB | recorded, no target | PASS | toolchain files: /home/runner/work/hd-lang/hd-lang/target/dist/hd |
| parallel-speedup | speedup, 50k lines, 4 threads on 2 cores vs 1 | 2.43x | ≥ 1.20x | PASS | by --jobs |
| cache-contention | dependency cache, 8 concurrent fetches: no corruption | intact | no corruption | PASS |  |
| cache-contention | dependency cache, 8 concurrent fetches: fetched once | 360 B | one fetch | PASS | one check 360 pack bytes, 2 connections. Parallel: 2 connections |
| cache-contention | compilation cache, 8 concurrent checks: no corruption | intact | no corruption | PASS |  |
| cache-contention | compilation cache, 8 concurrent checks: modules checked | 9 | one cold check, zero warm | PASS | one cold check: 9.0 modules. Eight warm checks: 0.0. |
| cache-growth | cache size after 100 edits, cap 5 MB | 4.7 MB | ≤ 5.0 MB | PASS | cap set by HD_CACHE_MAX_SIZE |
| io-per-check | source files read, warm check after one edit | 1 | ≤ 1 | PASS | 80 stat'ed; 79 source files; edited src/m039.hd |
| fetch-dedup | connections to the remote, 4 worktrees | 2 | = the first worktree's | PASS | first tree 2 connections, 360 pack bytes. Four trees 360 pack bytes. |

## Pillar 3

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| runtime | route-search: Wasmtime / go | 0.54x | ≤ 1.50x | PASS | validated output, median of 3 fresh processes, hd 69 ms, go 127 ms. Sampled 2 of 24 matched workloads. |
| runtime | route-search: Wasmtime / rust | 1.92x | ≤ 1.50x | FAIL | validated output, median of 3 fresh processes, hd 69 ms, rust 36 ms. Sampled 2 of 24 matched workloads. |
| runtime | langarena-life: Wasmtime / go | 2.76x | ≤ 1.50x | FAIL | validated output, median of 3 fresh processes, hd 171 ms, go 62 ms. Sampled 2 of 24 matched workloads. |
| runtime | langarena-life: Wasmtime / rust | 1.50x | ≤ 1.50x | PASS | validated output, median of 3 fresh processes, hd 171 ms, rust 114 ms. Sampled 2 of 24 matched workloads. |
| allocations | guest allocator calls per iteration | unknown | zero in loops, at most one in a chain | N/A | requires checked audit runtime event counters |
| size-startup-heap | tiny program, release Wasm size | 4871 B | ≤ 2048 B | FAIL | benchmarks: fib 4720 B, sum 4550 B, string-build 7706 B, map 8013 B, sort 12205 B |
| size-startup-heap | tiny program, start to first output | 2.0 ms | ≤ 5.0 ms | PASS | release build, run as hd FILE.cwasm |
| size-startup-heap | peak RSS above baseline, map: hd / Node | 0.50x | ≤ 2.00x | PASS | process RSS above empty program: hd 7.0 MB, Node 14.2 MB. Guest heap unavailable. |
| size-startup-heap | peak RSS above baseline, string-build: hd / Node | 0.11x | ≤ 2.00x | PASS | process RSS above empty program: hd 2.2 MB, Node 20.0 MB. Guest heap unavailable. |
| host-call-overhead | Console println, per call | 3.3 µs | ≤ 1.0 µs | FAIL | 100000 calls including I/O, less baseline; release build, run as hd FILE.cwasm |
| host-call-overhead | Fs read_text!, per call | 8.9 µs | ≤ 10 µs | PASS | 10000 calls including I/O, less baseline; release build, run as hd FILE.cwasm Timing change ≤10%: noise. |
| host-call-overhead | serde boundary (list_dir!), per call | 16 µs | ≤ 5.0 µs | FAIL | 10000 calls including I/O, less baseline; release build, run as hd FILE.cwasm Timing change ≤10%: noise. |
| suspension-overhead | await of a ready value, per await | noise | ≤ 100 ns | N/A | no positive median difference from the empty loop |
| suspension-overhead | all! of two ready tasks, throughput | 14.8M/s | ≥ 1.0M/s | PASS | 135 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | race! of two ready tasks, throughput | 9.8M/s | ≥ 1.0M/s | PASS | 205 ns per iteration; release build, run as hd FILE.cwasm |
| serde-throughput | JSON encode, hd / Node MB/s | 0.38x | ≥ 0.50x | FAIL | 7 paired ratios, p25 0.38x, p75 0.39x; hd 231 MB/s (45488 B document), Node 609 MB/s; HD work 405 ms over 2160 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| serde-throughput | JSON decode, hd / Node MB/s | 0.54x | ≥ 0.50x | PASS | 7 paired ratios, p25 0.54x, p75 0.56x; hd 126 MB/s (45488 B document), Node 232 MB/s; HD work 474 ms over 1380 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | string build, hd / Node MB/s | 7.99x | ≥ 0.50x | PASS | 7 paired ratios, p25 7.87x, p75 8.17x; hd 1461 MB/s (1088890 B document), Node 185 MB/s; HD work 398 ms over 560 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | split, hd / Node MB/s | 1.51x | ≥ 0.50x | PASS | 7 paired ratios, p25 1.49x, p75 1.51x; hd 571 MB/s (1088890 B document), Node 381 MB/s; HD work 455 ms over 250 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | regex find_all, hd / Node MB/s | 0.94x | ≥ 0.50x | PASS | 7 paired ratios, p25 0.92x, p75 0.97x; hd 117 MB/s (1088890 B document), Node 125 MB/s; HD work 400 ms over 45 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| dead-code | Wasm bytes per 1,000 lines | 8444 B | ≤ 10240 B | PASS | 15910 B at 1075 lines, 91915 B at 10076 lines; release build, run as hd FILE.wasm |
| dead-code | no unused std in the program | none | none | PASS | 908 B either way; checked sizes, and import and export names |
| long-run-memory | RSS growth after warm-up, 10 min | - | ≤ 10.0 MB | N/A | scheduled weekly on Sunday at 00 UTC |

## Correctness gate

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| conformance | node and wasmtime pass rate, known failures excluded | 100.0% | ≥ 100.0% | PASS | 9699 of 9699 unlisted passed, 0 known. https://github.com/HerringtonDarkholme/hd-lang/actions/runs/51500904031 (cd2222bc8d105e65b2722868668c4a99f7d2141b) |
| conformance | checked pass rate, known failures excluded | 100.0% | ≥ 100.0% | PASS | 4752 of 4752 unlisted passed, 0 known. https://github.com/HerringtonDarkholme/hd-lang/actions/runs/51500904031 (cd2222bc8d105e65b2722868668c4a99f7d2141b) |
| conformance | optimized pass rate, known failures excluded | 100.0% | ≥ 100.0% | PASS | 4752 of 4752 unlisted passed, 0 known. https://github.com/HerringtonDarkholme/hd-lang/actions/runs/51500904031 (cd2222bc8d105e65b2722868668c4a99f7d2141b) |
| conformance | checked optimized pass rate, known failures excluded | 100.0% | ≥ 100.0% | PASS | 4752 of 4752 unlisted passed, 0 known. https://github.com/HerringtonDarkholme/hd-lang/actions/runs/51500904031 (cd2222bc8d105e65b2722868668c4a99f7d2141b) |
| conformance | CLI pass rate, known failures excluded | 100.0% | ≥ 100.0% | PASS | 562 of 562 unlisted passed, 0 known. https://github.com/HerringtonDarkholme/hd-lang/actions/runs/51500904031 (cd2222bc8d105e65b2722868668c4a99f7d2141b) |
| conformance | listed known failures | 0 | ≤ 0 | PASS | KNOWN_FAILURES.tsv |
| incremental-soundness | incremental equals clean, after each edit | 100.0% | ≥ 100.0% | PASS | 20 of 20 runs matched over 16 edits |

## Recent runs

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
- [2026-12-12T05](daily/2026-12-12T05.json)
- [2026-12-11T13](daily/2026-12-11T13.json)
