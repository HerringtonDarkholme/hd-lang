# Daily goal metrics

Finished: 2026-12-22T19:27:59.438Z. Commit: 1794351eaadba9fe358338924b1764caa4dbdc5c.
Machine: ubuntu-latest, 4 CPUs (AMD EPYC 9V74 80-Core Processor).
Compiler: target/dist/hd.

306 passed, 15 failed, 0 n/a.

Timing movements of 10% or less are flagged as noise, not regressions.

## Changed since the previous run

- edit-latency: p50 check after an edit: pass 37 ms → pass 31 ms
- edit-latency: p95 check after an edit: pass 40 ms → pass 34 ms
- cold-check: median cold check, 10k lines: pass 247 ms → pass 196 ms
- pathological: overlapping-from: time at 4x: pass 68 ms → pass 54 ms
- pathological: iterator-chain: time at 4x: pass 44 ms → pass 35 ms
- pathological: wide-list-literal: time at 4x: pass 149 ms → pass 125 ms
- pathological: large-enum-match: time at 4x: pass 40 ms → pass 35 ms
- pathological: question-chain: time at 4x: pass 43 ms → pass 35 ms
- pathological: big-file: time at 4x: pass 356 ms → pass 251 ms
- fmt: hd fmt, 10k lines: pass 32 ms → pass 26 ms
- resources: check --tests, num-hd, 2 workers, cold: pass 937 ms, 128.6 MB → pass 755 ms, 131.3 MB
- resources: check --tests, num-hd, 2 workers, warm: pass 21 ms, 26.4 MB → pass 16 ms, 28.5 MB
- resources: check --tests, num-hd, 2 workers, edit: pass 194 ms, 94.7 MB → pass 160 ms, 100.7 MB
- long-session: RSS growth, REPL inputs 100 to 1000: pass 10.0 MB → fail 26.6 MB
- startup: hd check empty.hd, settled: wall time: pass 4.0 ms → pass 3.0 ms
- startup: hd check empty.hd, settled: peak RSS: fail 17.9 MB → fail 15.9 MB
- cache-contention: compilation cache, 8 concurrent checks: written once: pass 36 files → fail 44 files
- cache-growth: cache size after 100 edits, cap 5 MB: pass 4.4 MB → pass 4.9 MB
- proptest-perf: property cases per second: fail 75k/s → pass 107k/s
- proptest-perf: time to shrink a known failure: pass 0.0 ms → pass 12 ms
- unit-test-perf: 1,000 unit tests, warm: pass 56 ms → pass 45 ms
- integration-test-perf: setup per integration test program: pass 1.4 ms → pass 1.1 ms
- integration-test-perf: cost per doc test: pass 5.4 ms → pass 4.0 ms
- runtime: map: hd / Node: pass 0.50x → pass 0.39x
- allocations: list loop, bytes per iteration: pass 0.00 B/iter → pass 0.45 B/iter
- allocations: map loop, bytes per iteration: pass 0.04 B/iter → pass 0.60 B/iter
- allocations: iterator chain, bytes per iteration: pass 0.12 B/iter → pass 0.00 B/iter
- size-startup-heap: tiny program, start to first output: pass 3.0 ms → pass 2.0 ms
- size-startup-heap: peak heap, map: hd / Node: pass 0.58x → pass 0.52x
- size-startup-heap: peak heap, string-build: hd / Node: pass 0.09x → pass 0.12x
- host-call-overhead: Console println, per call: fail 3.9 µs → fail 3.0 µs
- host-call-overhead: serde boundary (list_dir!), per call: fail 19 µs → fail 16 µs
- suspension-overhead: all! of two ready tasks, throughput: pass 10.8M/s → pass 14.8M/s
- suspension-overhead: race! of two ready tasks, throughput: pass 8.0M/s → pass 9.5M/s

## Pillar 1

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| edit-latency | p50 check after an edit | 31 ms | ≤ 50 ms | PASS |  |
| edit-latency | p95 check after an edit | 34 ms | ≤ 200 ms | PASS |  |
| cold-check | median cold check, 10k lines | 196 ms | ≤ 1000 ms | PASS |  |
| test-latency | median edit-then-test | 106 ms | ≤ 300 ms | PASS | Timing change ≤10%: noise. |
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
| pathological | overlapping-from: time at 4x | 54 ms | ≤ 2000 ms | PASS |  |
| pathological | overlapping-from: peak RSS at 4x | 77.1 MB | ≤ 200.0 MB | PASS |  |
| pathological | overlapping-from: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 39.0 → 54.0 ms, start-up 28.0 ms |
| pathological | deep-blocks: time at 4x | 30 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | deep-blocks: peak RSS at 4x | 72.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-blocks: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 29.0 → 30.0 ms, start-up 28.0 ms |
| pathological | deep-parens: time at 4x | 27 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | deep-parens: peak RSS at 4x | 70.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-parens: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 28.0 → 27.0 ms, start-up 28.0 ms |
| pathological | method-chain: time at 4x | 35 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | method-chain: peak RSS at 4x | 69.4 MB | ≤ 200.0 MB | PASS |  |
| pathological | method-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 32.0 → 35.0 ms, start-up 28.0 ms |
| pathological | iterator-chain: time at 4x | 35 ms | ≤ 2000 ms | PASS |  |
| pathological | iterator-chain: peak RSS at 4x | 66.8 MB | ≤ 200.0 MB | PASS |  |
| pathological | iterator-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 32.0 → 35.0 ms, start-up 28.0 ms |
| pathological | wide-list-literal: time at 4x | 125 ms | ≤ 2000 ms | PASS |  |
| pathological | wide-list-literal: peak RSS at 4x | 98.8 MB | ≤ 200.0 MB | PASS |  |
| pathological | wide-list-literal: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 74.0 → 125.0 ms, start-up 28.0 ms |
| pathological | large-enum-match: time at 4x | 35 ms | ≤ 2000 ms | PASS |  |
| pathological | large-enum-match: peak RSS at 4x | 71.8 MB | ≤ 200.0 MB | PASS |  |
| pathological | large-enum-match: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 30.0 → 35.0 ms, start-up 28.0 ms |
| pathological | deep-generic: time at 4x | 29 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | deep-generic: peak RSS at 4x | 71.2 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-generic: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 29.0 → 29.0 ms, start-up 28.0 ms |
| pathological | question-chain: time at 4x | 35 ms | ≤ 2000 ms | PASS |  |
| pathological | question-chain: peak RSS at 4x | 71.4 MB | ≤ 200.0 MB | PASS |  |
| pathological | question-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 32.0 → 35.0 ms, start-up 28.0 ms |
| pathological | big-file: time at 4x | 251 ms | ≤ 2000 ms | PASS |  |
| pathological | big-file: peak RSS at 4x | 114.6 MB | ≤ 200.0 MB | PASS |  |
| pathological | big-file: growth exponent | 1.02 | ≤ 1.30 | PASS | 2x→4x; 138.0 → 251.0 ms, start-up 28.0 ms |
| scale | fn-items check | 4.10x | ≤ 5x | PASS | hashes 148517 → 608267 (4.10x, limit 5.00x) |
| scale | fn-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 24500 → 98000 (4.00x, limit 5.00x) |
| scale | fn-items build | 4.06x | ≤ 5x | PASS | hashes 453140 → 1837698 (4.06x, limit 5.00x) |
| scale | bang-chain check | 4.09x | ≤ 5x | PASS | hashes 141703 → 580224 (4.09x, limit 5.00x) |
| scale | bang-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 20500 → 82000 (4.00x, limit 5.00x) |
| scale | bang-chain build | 4.06x | ≤ 5x | PASS | hashes 447458 → 1814736 (4.06x, limit 5.00x) |
| scale | struct-items check | 4.12x | ≤ 5x | PASS | hashes 159739 → 658047 (4.12x, limit 5.00x) |
| scale | struct-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 48000 → 192000 (4.00x, limit 5.00x) |
| scale | struct-items build | 4.03x | ≤ 5x | PASS | hashes 597182 → 2406785 (4.03x, limit 5.00x) |
| scale | enum-items check | 4.08x | ≤ 5x | PASS | hashes 414762 → 1693712 (4.08x, limit 5.00x) |
| scale | enum-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 94000 → 376000 (4.00x, limit 5.00x) |
| scale | enum-items build | 4.03x | ≤ 5x | PASS | hashes 1253380 → 5056675 (4.03x, limit 5.00x) |
| scale | trait-items check | 4.03x | ≤ 5x | PASS | hashes 765750 → 3082760 (4.03x, limit 5.00x) |
| scale | trait-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 90000 → 360000 (4.00x, limit 5.00x) |
| scale | trait-items build | 4.03x | ≤ 5x | PASS | hashes 1557732 → 6275292 (4.03x, limit 5.00x) |
| scale | impl-methods check | 4.11x | ≤ 5x | PASS | hashes 238404 → 980353 (4.11x, limit 5.00x) |
| scale | impl-methods fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 34000 → 136000 (4.00x, limit 5.00x) |
| scale | impl-methods build | 4.06x | ≤ 5x | PASS | hashes 658687 → 2673100 (4.06x, limit 5.00x) |
| scale | traits-of-one-struct check | 4.06x | ≤ 5x | PASS | hashes 541723 → 2198237 (4.06x, limit 5.00x) |
| scale | traits-of-one-struct fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 58500 → 234000 (4.00x, limit 5.00x) |
| scale | traits-of-one-struct build | 4.05x | ≤ 5x | PASS | hashes 1056770 → 4279846 (4.05x, limit 5.00x) |
| scale | impls-of-one-trait check | 4.06x | ≤ 5x | PASS | hashes 483482 → 1965249 (4.06x, limit 5.00x) |
| scale | impls-of-one-trait fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 58500 → 234000 (4.00x, limit 5.00x) |
| scale | impls-of-one-trait build | 4.03x | ≤ 5x | PASS | hashes 1369877 → 5525536 (4.03x, limit 5.00x) |
| scale | operator-impls check | 4.06x | ≤ 5x | PASS | hashes 609953 → 2475092 (4.06x, limit 5.00x) |
| scale | operator-impls fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 92000 → 368000 (4.00x, limit 5.00x) |
| scale | operator-impls build | 4.04x | ≤ 5x | PASS | hashes 1374522 → 5549306 (4.04x, limit 5.00x) |
| scale | derive-items check | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | derive-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 82000 → 328000 (4.00x, limit 5.00x) |
| scale | derive-items build | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | dyn-values check | 4.05x | ≤ 5x | PASS | hashes 701200 → 2836713 (4.05x, limit 5.00x) |
| scale | dyn-values fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 62000 → 248000 (4.00x, limit 5.00x) |
| scale | dyn-values build | 4.00x | ≤ 5x | PASS | scope_probes 10500 → 42000 (4.00x, limit 5.00x) |
| scale | consts check | 4.18x | ≤ 5x | PASS | hashes 40662 → 169886 (4.18x, limit 5.00x) |
| scale | consts fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | consts build | 4.03x | ≤ 5x | PASS | hashes 202162 → 815479 (4.03x, limit 5.00x) |
| scale | local-items check | 4.05x | ≤ 5x | PASS | hashes 451109 → 1828940 (4.05x, limit 5.00x) |
| scale | local-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 79500 → 318000 (4.00x, limit 5.00x) |
| scale | local-items build | 4.03x | ≤ 5x | PASS | hashes 1216260 → 4902145 (4.03x, limit 5.00x) |
| scale | syntax-items check | 4.00x | ≤ 5x | PASS | item_body_checks 1900 → 7600 (4.00x, limit 5.00x) |
| scale | syntax-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 321000 → 1284000 (4.00x, limit 5.00x) |
| scale | syntax-items build | 4.00x | ≤ 5x | PASS | item_body_checks 1900 → 7600 (4.00x, limit 5.00x) |
| scale | struct-chain check | 4.14x | ≤ 5x | PASS | hashes 103914 → 429705 (4.14x, limit 5.00x) |
| scale | struct-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 21000 → 84000 (4.00x, limit 5.00x) |
| scale | struct-chain-values check | 4.07x | ≤ 5x | PASS | hashes 86506 → 351739 (4.07x, limit 5.00x) |
| scale | struct-chain-values fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | struct-chain-values build | 4.00x | ≤ 5x | PASS | scope_probes 3400 → 13600 (4.00x, limit 5.00x) |
| scale | modules check | 4.03x | ≤ 5x | PASS | hashes 625008 → 2520693 (4.03x, limit 5.00x) |
| scale | modules fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 36000 → 144000 (4.00x, limit 5.00x) |
| scale | modules build | 4.03x | ≤ 5x | PASS | hashes 939920 → 3791308 (4.03x, limit 5.00x) |
| scale | use-names check | 4.09x | ≤ 5x | PASS | hashes 158312 → 646747 (4.09x, limit 5.00x) |
| scale | use-names fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 36000 → 144000 (4.00x, limit 5.00x) |
| scale | use-names build | 4.05x | ≤ 5x | PASS | hashes 463473 → 1876213 (4.05x, limit 5.00x) |
| scale | generic-fns check | 4.10x | ≤ 5x | PASS | hashes 222556 → 912932 (4.10x, limit 5.00x) |
| scale | generic-fns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 41500 → 166000 (4.00x, limit 5.00x) |
| scale | generic-fns build | 4.04x | ≤ 5x | PASS | hashes 786758 → 3176839 (4.04x, limit 5.00x) |
| scale | generic-params check | 4.01x | ≤ 5x | PASS | hashes 8940 → 35806 (4.01x, limit 5.00x) |
| scale | generic-params fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 1800 → 7200 (4.00x, limit 5.00x) |
| scale | generic-params build | 4.00x | ≤ 5x | PASS | scope_probes 500 → 2000 (4.00x, limit 5.00x) |
| scale | param-bounds check | 4.07x | ≤ 5x | PASS | hashes 39722 → 161483 (4.07x, limit 5.00x) |
| scale | param-bounds fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 7100 → 28400 (4.00x, limit 5.00x) |
| scale | param-bounds build | 4.05x | ≤ 5x | PASS | hashes 50961 → 206459 (4.05x, limit 5.00x) |
| scale | type-defaults check | 4.00x | ≤ 5x | PASS | allocs 579563 → 2320229 (4.00x, limit 5.00x) |
| scale | type-defaults fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 118000 → 472000 (4.00x, limit 5.00x) |
| scale | type-defaults build | 4.01x | ≤ 5x | PASS | hashes 1772576 → 7110586 (4.01x, limit 5.00x) |
| scale | alias-chain check | 4.00x | ≤ 5x | PASS | type_nodes 2999 → 11999 (4.00x, limit 5.00x) |
| scale | alias-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 9200 → 36800 (4.00x, limit 5.00x) |
| scale | alias-chain build | 4.00x | ≤ 5x | PASS | type_nodes 2999 → 11999 (4.00x, limit 5.00x) |
| scale | row-chain check | 4.08x | ≤ 5x | PASS | hashes 171595 → 700122 (4.08x, limit 5.00x) |
| scale | row-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 35000 → 140000 (4.00x, limit 5.00x) |
| scale | row-chain build | 4.05x | ≤ 5x | PASS | hashes 519543 → 2102278 (4.05x, limit 5.00x) |
| scale | row-traits check | 4.00x | ≤ 5x | PASS | scope_probes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | row-traits fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 7400 → 29600 (4.00x, limit 5.00x) |
| scale | row-traits build | 4.00x | ≤ 5x | PASS | scope_probes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | closures check | 4.03x | ≤ 5x | PASS | hashes 136132 → 548360 (4.03x, limit 5.00x) |
| scale | closures fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 28000 → 112000 (4.00x, limit 5.00x) |
| scale | closures build | 4.01x | ≤ 5x | PASS | hashes 685033 → 2748101 (4.01x, limit 5.00x) |
| scale | generic-local-fns check | 4.08x | ≤ 5x | PASS | hashes 190998 → 779492 (4.08x, limit 5.00x) |
| scale | generic-local-fns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 42000 → 168000 (4.00x, limit 5.00x) |
| scale | generic-local-fns build | 4.03x | ≤ 5x | PASS | hashes 987304 → 3974352 (4.03x, limit 5.00x) |
| scale | let-statements check | 4.13x | ≤ 5x | PASS | hashes 30768 → 126925 (4.13x, limit 5.00x) |
| scale | let-statements fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 20000 → 80000 (4.00x, limit 5.00x) |
| scale | let-statements build | 4.11x | ≤ 5x | PASS | hashes 247080 → 1016544 (4.11x, limit 5.00x) |
| scale | matches check | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | matches fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 47000 → 188000 (4.00x, limit 5.00x) |
| scale | matches build | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | enum-arms check | 4.25x | ≤ 5x | PASS | hashes 50211 → 213163 (4.25x, limit 5.00x) |
| scale | enum-arms fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 22500 → 90000 (4.00x, limit 5.00x) |
| scale | enum-arms build | 4.06x | ≤ 5x | PASS | hashes 186671 → 758513 (4.06x, limit 5.00x) |
| scale | tuple-patterns check | 4.07x | ≤ 5x | PASS | hashes 92767 → 377149 (4.07x, limit 5.00x) |
| scale | tuple-patterns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 27500 → 110000 (4.00x, limit 5.00x) |
| scale | tuple-patterns build | 4.01x | ≤ 5x | PASS | hashes 380368 → 1525018 (4.01x, limit 5.00x) |
| scale | range-patterns check | 4.07x | ≤ 5x | PASS | hashes 208503 → 848940 (4.07x, limit 5.00x) |
| scale | range-patterns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 59000 → 236000 (4.00x, limit 5.00x) |
| scale | range-patterns build | 4.03x | ≤ 5x | PASS | hashes 746754 → 3010912 (4.03x, limit 5.00x) |
| scale | wide-struct check | 4.13x | ≤ 5x | PASS | hashes 43291 → 178802 (4.13x, limit 5.00x) |
| scale | wide-struct fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 27000 → 108000 (4.00x, limit 5.00x) |
| scale | wide-struct build | 4.02x | ≤ 5x | PASS | hashes 214541 → 862666 (4.02x, limit 5.00x) |
| scale | call-args check | 4.00x | ≤ 5x | PASS | type_nodes 400 → 1600 (4.00x, limit 5.00x) |
| scale | call-args fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 400 → 1600 (4.00x, limit 5.00x) |
| scale | call-args build | 4.00x | ≤ 5x | PASS | lexed_bytes 400 → 1600 (4.00x, limit 5.00x) |
| scale | binary-chain check | 4.00x | ≤ 5x | PASS | lexed_bytes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | binary-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | binary-chain build | 4.01x | ≤ 5x | PASS | use_facts 6488 → 25988 (4.01x, limit 5.00x) |
| scale | interpolation check | 4.00x | ≤ 5x | PASS | lexed_bytes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | interpolation fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | interpolation build | 4.08x | ≤ 5x | PASS | hashes 751905 → 3067745 (4.08x, limit 5.00x) |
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
| scale | option-nest build | 4.11x | ≤ 5x | PASS | hashes 10252 → 42096 (4.11x, limit 5.00x) |
| scale | list-type-nest check | 4.11x | ≤ 5x | PASS | hashes 5953 → 24450 (4.11x, limit 5.00x) |
| scale | list-type-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | list-type-nest build | 4.89x | ≤ 5x | PASS | hashes 367918 → 1797941 (4.89x, limit 5.00x) |
| scale | generic-nest check | 4.30x | ≤ 5x | PASS | hashes 1139 → 4903 (4.30x, limit 5.00x) |
| scale | generic-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-nest build | 4.64x | ≤ 5x | PASS | hashes 6059 → 28126 (4.64x, limit 5.00x) |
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
| scale | call-nest build | 3.16x | ≤ 5x | PASS | hashes 3243 → 10242 (3.16x, limit 5.00x) |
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
| fixit-safety | fix-its that add no error | 100.0% | ≥ 100.0% | PASS | 36 of 36 safe |
| fmt | hd fmt, 10k lines | 26 ms | ≤ 200 ms | PASS |  |
| fmt | second hd fmt changes nothing | no change | idempotent | PASS |  |
| check-cost | checked run time / unchecked run time | 2.83x | ≤ 1.30x | FAIL | median of 7 interleaved paired ratios; checked 328 ms, unchecked 117 ms |
| dev-speed | geomean dev / optimized | 2.26x | ≤ 4.00x | PASS | fib 1.01x, sum 2.57x, string-build 3.50x, map 3.55x, sort 1.83x |
| dev-speed | worst case dev / optimized | 3.55x | ≤ 10.00x | PASS | map |

## Pillar 2

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| resources | warm check, 10k lines: CPU time | 0.0 ms | ≤ 200 ms | PASS |  |
| resources | warm check, 10k lines: peak RSS | 27.3 MB | ≤ 50.0 MB | PASS |  |
| resources | check, small, cold | 0.18 CPU-s, 95.5 MB | completes ≤ 30 s | PASS | wall 115 ms |
| resources | check, small, warm | 0.00 CPU-s, 25.3 MB | completes ≤ 30 s | PASS | wall 7.0 ms |
| resources | test, small, cold | 1.04 CPU-s, 176.0 MB | completes ≤ 30 s | PASS | wall 568 ms |
| resources | test, small, warm | 0.01 CPU-s, 44.1 MB | completes ≤ 30 s | PASS | wall 17 ms |
| resources | build, small, cold | 0.96 CPU-s, 163.5 MB | completes ≤ 30 s | PASS | wall 514 ms |
| resources | build, small, warm | 0.00 CPU-s, 27.3 MB | completes ≤ 30 s | PASS | wall 6.0 ms |
| resources | check, 10k, cold | 0.36 CPU-s, 115.8 MB | completes ≤ 30 s | PASS | wall 206 ms |
| resources | check, 10k, warm | 0.00 CPU-s, 27.3 MB | completes ≤ 30 s | PASS | wall 7.0 ms |
| resources | test, 10k, cold | 1.69 CPU-s, 221.3 MB | completes ≤ 30 s | PASS | wall 964 ms |
| resources | test, 10k, warm | 0.05 CPU-s, 66.8 MB | completes ≤ 30 s | PASS | wall 36 ms |
| resources | build, 10k, cold | 0.96 CPU-s, 163.5 MB | completes ≤ 30 s | PASS | wall 515 ms |
| resources | build, 10k, warm | 0.00 CPU-s, 27.5 MB | completes ≤ 30 s | PASS | wall 7.0 ms |
| resources | check, 50k, cold | 1.20 CPU-s, 188.7 MB | completes ≤ 150 s | PASS | wall 640 ms |
| resources | check, 50k, warm | 0.00 CPU-s, 31.0 MB | completes ≤ 150 s | PASS | wall 12 ms |
| resources | test, 50k, cold | 4.60 CPU-s, 445.4 MB | completes ≤ 150 s | PASS | wall 2779 ms |
| resources | test, 50k, warm | 0.18 CPU-s, 119.3 MB | completes ≤ 150 s | PASS | wall 108 ms |
| resources | build, 50k, cold | 1.00 CPU-s, 179.6 MB | completes ≤ 150 s | PASS | wall 545 ms |
| resources | build, 50k, warm | 0.01 CPU-s, 33.5 MB | completes ≤ 150 s | PASS | wall 11 ms |
| resources | check --tests, num-hd, 2 workers, cold | 755 ms, 131.3 MB | completes ≤ 150 s | PASS | wall and peak RSS, median of 3 |
| resources | check --tests, num-hd, 2 workers, warm | 16 ms, 28.5 MB | completes ≤ 150 s | PASS | wall and peak RSS, median of 3 |
| resources | check --tests, num-hd, 2 workers, edit | 160 ms, 100.7 MB | completes ≤ 150 s | PASS | wall and peak RSS, median of 3 |
| long-session | RSS growth, REPL inputs 100 to 1000 | 26.6 MB | ≤ 22.0 MB | FAIL | RSS 131.3 MB at input 100, 135.2 MB at input 1000; build per input 84 ms at 50, 68 ms at 1000; 4 KiB pages |
| startup | hd --version: wall time | 3.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: peak RSS | 10.3 MB | ≤ 10.0 MB | FAIL |  |
| startup | hd check empty.hd, just written: wall time | 4.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: peak RSS | 18.2 MB | ≤ 10.0 MB | FAIL |  |
| startup | hd check empty.hd, settled: wall time | 3.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: peak RSS | 15.9 MB | ≤ 10.0 MB | FAIL |  |
| concurrency | p95 latency at N = 4 vs N = 1 | 1.60x | ≤ 1.50x | FAIL | p95 110 ms at N = 1; 4 cores; total CPU 300 ms |
| concurrency | p95 latency at N = 16 vs N = 1 | 2.66x | ≤ 6.00x | PASS | p95 110 ms at N = 1; 4 cores; total CPU 720 ms |
| concurrency | total CPU growth exponent, N = 1 to 16 | 0.52 | &lt; 1.00 (sublinear) | PASS | 170 ms at N = 1, 720 ms at N = 16 |
| disk | artifacts per worktree | 0.0 MB | ≤ 10.0 MB | PASS | 10 files; HD_CACHE 13.9 MB, shared per user, not counted |
| disk | toolchain, once per machine | 41.8 MB | recorded, no target | PASS | toolchain files: /home/runner/work/hd-lang/hd-lang/target/dist/hd |
| parallel-speedup | speedup, 50k lines, 4 threads on 2 cores vs 1 | 2.45x | ≥ 1.20x | PASS | by --jobs |
| cache-contention | dependency cache, 8 concurrent fetches: no corruption | intact | no corruption | PASS |  |
| cache-contention | dependency cache, 8 concurrent fetches: fetched once | 2 | ≤ 2, one check's connections | PASS | connections to the remote |
| cache-contention | compilation cache, 8 concurrent checks: no corruption | intact | no corruption | PASS |  |
| cache-contention | compilation cache, 8 concurrent checks: written once | 44 files | the files of one check's cache | FAIL | one check alone: 37 files |
| cache-growth | cache size after 100 edits, cap 5 MB | 4.9 MB | ≤ 5.0 MB | PASS | cap set by HD_CACHE_MAX_SIZE |
| io-per-check | source files read, warm check after one edit | 1 | ≤ 1 | PASS | 80 stat'ed; 79 source files; edited src/m039.hd |
| fetch-dedup | connections to the remote, 4 worktrees | 2 | = the first worktree's | PASS | the first worktree's: 2 |

## Pillar 3

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| proptest-perf | property cases per second | 107k/s | ≥ 100k/s | PASS | 6000 extra cases took 56 ms; hd test, median of 3 |
| proptest-perf | time to shrink a known failure | 12 ms | ≤ 1000 ms | PASS | shrink=500 minus shrink=0, median of 3 |
| unit-test-perf | 1,000 unit tests, warm | 45 ms | ≤ 1000 ms | PASS | the run reports 1000 of 1000 passed |
| unit-test-perf | overhead per unit test | 0.0 ms | ≤ 1.0 ms | PASS | 100 tests: 15 ms |
| integration-test-perf | setup per integration test program | 1.1 ms | ≤ 20 ms | PASS | 10 programs: 25 ms for 21 tests, 1.2 ms per test |
| integration-test-perf | total time growth in programs | 0.732 | exponent &lt; 1 (sublinear) | PASS | beyond the 0-program run: 4.0 ms at 2, 13 ms at 10 programs |
| integration-test-perf | cost per doc test | 4.0 ms | ≤ 20 ms | PASS | 10 doc tests: 48 ms; the run reports 11 of 11 passed |
| runtime | geomean hd / Node | 0.19x | ≤ 1.50x | PASS | 5 cases |
| runtime | fib: hd / Node | 0.38x | ≤ 3.00x | PASS | hd 2.9 ms (p10 2.9, p90 2.9), Node 7.7 ms; release build, run as hd FILE.cwasm |
| runtime | sum: hd / Node | 0.06x | ≤ 3.00x | PASS | hd 2.7 ms (p10 2.7, p90 2.8), Node 43 ms; release build, run as hd FILE.cwasm |
| runtime | string-build: hd / Node | 0.13x | ≤ 3.00x | PASS | hd 0.7 ms (p10 0.7, p90 0.7), Node 5.3 ms; release build, run as hd FILE.cwasm |
| runtime | map: hd / Node | 0.39x | ≤ 3.00x | PASS | hd 2.3 ms (p10 2.3, p90 2.4), Node 6.0 ms; release build, run as hd FILE.cwasm |
| runtime | sort: hd / Node | 0.23x | ≤ 3.00x | PASS | hd 4.3 ms (p10 4.3, p90 4.4), Node 19 ms; release build, run as hd FILE.cwasm |
| allocations | counted loop, bytes per iteration | 0.00 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | list loop, bytes per iteration | 0.45 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | map loop, bytes per iteration | 0.60 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | iterator chain, bytes per iteration | 0.00 B/iter | ≤ 1 allocation (≤ 32 B/iter) | PASS | release build, run as hd FILE.wasm |
| size-startup-heap | tiny program, release Wasm size | 4871 B | ≤ 2048 B | FAIL | benchmarks: fib 4720 B, sum 4550 B, string-build 7706 B, map 8013 B, sort 12205 B |
| size-startup-heap | tiny program, start to first output | 2.0 ms | ≤ 5.0 ms | PASS | release build, run as hd FILE.cwasm |
| size-startup-heap | peak heap, map: hd / Node | 0.52x | ≤ 2.00x | PASS | hd +7.3 MB, Node +14.2 MB over an empty program |
| size-startup-heap | peak heap, string-build: hd / Node | 0.12x | ≤ 2.00x | PASS | hd +2.4 MB, Node +20.1 MB over an empty program |
| host-call-overhead | Console println, per call | 3.0 µs | ≤ 1.0 µs | FAIL | 100000 calls; release build, run as hd FILE.cwasm |
| host-call-overhead | Fs read_text!, per call | 8.9 µs | ≤ 10 µs | PASS | 10000 calls; release build, run as hd FILE.cwasm Timing change ≤10%: noise. |
| host-call-overhead | serde boundary (list_dir!), per call | 16 µs | ≤ 5.0 µs | FAIL | 10000 calls; release build, run as hd FILE.cwasm |
| suspension-overhead | await of a ready value, per await | 0.00 ns | ≤ 100 ns | PASS | 0.00 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | all! of two ready tasks, throughput | 14.8M/s | ≥ 1.0M/s | PASS | 135 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | race! of two ready tasks, throughput | 9.5M/s | ≥ 1.0M/s | PASS | 210 ns per iteration; release build, run as hd FILE.cwasm |
| serde-throughput | JSON encode, hd / Node MB/s | 0.39x | ≥ 0.50x | FAIL | median of 7 interleaved paired ratios; hd 236 MB/s (45488 B document), Node 605 MB/s; HD work 463 ms over 2520 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| serde-throughput | JSON decode, hd / Node MB/s | 0.54x | ≥ 0.50x | PASS | median of 7 interleaved paired ratios; hd 128 MB/s (45488 B document), Node 233 MB/s; HD work 509 ms over 1500 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | string build, hd / Node MB/s | 8.09x | ≥ 0.50x | PASS | median of 7 interleaved paired ratios; hd 1489 MB/s (1088890 B document), Node 181 MB/s; HD work 293 ms over 420 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | split, hd / Node MB/s | 1.39x | ≥ 0.50x | PASS | median of 7 interleaved paired ratios; hd 575 MB/s (1088890 B document), Node 415 MB/s; HD work 506 ms over 280 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | regex find_all, hd / Node MB/s | 0.90x | ≥ 0.50x | PASS | median of 7 interleaved paired ratios; hd 116 MB/s (1088890 B document), Node 129 MB/s; HD work 449 ms over 50 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| dead-code | Wasm bytes per 1,000 lines | 8444 B | ≤ 10240 B | PASS | 15910 B at 1075 lines, 91915 B at 10076 lines; release build, run as hd FILE.wasm |
| dead-code | no unused std in the program | none | none | PASS | 908 B either way; checked sizes, and import and export names |
| long-run-memory | RSS growth after warm-up, 1 min | 0.0 MB | ≤ 10.0 MB | PASS | 27450000 requests; RSS 26.6 MB after warm-up, 26.6 MB at the end; release build, run as hd FILE.cwasm |

## Correctness gate

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| conformance | pass rate, known failures excluded | 100.0% | ≥ 100.0% | PASS | 10253 of 10253 unlisted cases passed |
| conformance | listed known failures | 0 | ≤ 0 | PASS | KNOWN_FAILURES.tsv |
| incremental-soundness | incremental equals clean, after each edit | 100.0% | ≥ 100.0% | PASS | 20 of 20 runs matched over 16 edits |

## Recent runs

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
- [2026-12-11T06](daily/2026-12-11T06.json)
- [2026-12-10T12](daily/2026-12-10T12.json)
