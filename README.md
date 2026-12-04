# Daily goal metrics

Finished: 2026-12-04T21:02:34.333Z. Commit: 11381861648c6e0de3617852a1c4fe9c1a1b483c.
Machine: ubuntu-latest, 4 CPUs (AMD EPYC 9V74 80-Core Processor).
Compiler: target/dist/hd.

293 passed, 20 failed, 5 n/a.

Timing movements of 10% or less are flagged as noise, not regressions.

## Changed since the previous run

- edit-latency: p50 check after an edit: pass 28 ms → pass 31 ms
- pathological: overlapping-from: time at 4x: pass 48 ms → pass 132 ms
- pathological: overlapping-from: peak RSS at 4x: pass 74.0 MB → pass 94.2 MB
- pathological: deep-blocks: time at 4x: pass 26 ms → pass 102 ms
- pathological: deep-blocks: peak RSS at 4x: pass 63.2 MB → pass 84.3 MB
- pathological: deep-parens: time at 4x: pass 31 ms → pass 96 ms
- pathological: deep-parens: peak RSS at 4x: pass 61.3 MB → pass 84.1 MB
- pathological: method-chain: time at 4x: pass 37 ms → pass 92 ms
- pathological: method-chain: peak RSS at 4x: pass 63.5 MB → pass 90.4 MB
- pathological: iterator-chain: time at 4x: pass 34 ms → pass 98 ms
- pathological: iterator-chain: peak RSS at 4x: pass 61.5 MB → pass 81.9 MB
- pathological: wide-list-literal: time at 4x: pass 52 ms → pass 114 ms
- pathological: wide-list-literal: peak RSS at 4x: pass 65.8 MB → pass 90.0 MB
- pathological: large-enum-match: time at 4x: pass 35 ms → pass 98 ms
- pathological: large-enum-match: peak RSS at 4x: pass 65.3 MB → pass 88.1 MB
- pathological: deep-generic: time at 4x: pass 25 ms → pass 102 ms
- pathological: deep-generic: peak RSS at 4x: pass 61.7 MB → pass 84.2 MB
- pathological: question-chain: time at 4x: pass 37 ms → pass 101 ms
- pathological: question-chain: peak RSS at 4x: pass 69.2 MB → pass 88.2 MB
- pathological: big-file: time at 4x: pass 116 ms → pass 183 ms
- scale: if-nest check: pass 3.91x → pass 12.08x
- scale: if-nest build: pass 4.08x → pass 12.08x
- scale: block-nest check: pass 3.94x → pass 12.23x
- scale: block-nest build: pass 4.04x → pass 12.23x
- scale: for-nest check: pass 5.58x → pass 11.60x
- scale: for-nest build: pass 4.07x → pass 11.60x
- scale: while-nest check: pass 3.87x → pass 12.08x
- scale: while-nest build: pass 4.00x → pass 12.08x
- scale: match-nest check: pass 4.83x → pass 12.83x
- scale: match-nest build: pass 4.22x → pass 12.83x
- scale: closure-nest check: pass 4.11x → pass 9.16x
- scale: closure-nest build: pass 7.50x → pass 9.16x
- scale: bit-nest fmt: pass 5.82x → pass 4.00x
- scale: fn-nest check: pass 3.97x → pass 10.74x
- scale: fn-nest build: pass 4.00x → pass 10.74x
- scale: module-path-nest check: pass 5.18x → pass 10.95x
- scale: module-path-nest fmt: pass 10.02x → pass 11.49x
- scale: module-path-nest build: pass 7.23x → pass 10.95x
- fmt: hd fmt, 10k lines: pass 30 ms → pass 26 ms
- startup: hd check empty.hd, just written: wall time: pass 6.2 ms → pass 5.0 ms
- startup: hd check empty.hd, settled: wall time: pass 5.6 ms → pass 4.0 ms
- concurrency: p95 latency at N = 4 vs N = 1: fail 1.80x → fail 1.56x
- concurrency: p95 latency at N = 16 vs N = 1: pass 3.72x → pass 3.04x
- concurrency: total CPU growth exponent, N = 1 to 16: pass 0.66 → pass 0.57
- proptest-perf: property cases per second: fail 98k/s → pass 113k/s
- proptest-perf: time to shrink a known failure: pass 1.4 ms → pass 2.0 ms
- integration-test-perf: setup per integration test program: pass 5.9 ms → pass 1.1 ms
- integration-test-perf: total time growth in programs: pass 0.879 → pass 0.599
- size-startup-heap: tiny program, start to first output: fail 5.9 ms → fail 6.5 ms
- size-startup-heap: peak heap, map: hd / Node: pass 0.50x → pass 0.60x
- size-startup-heap: peak heap, string-build: hd / Node: pass 0.15x → pass 0.17x
- suspension-overhead: await of a ready value, per await: pass 0.92 ns → pass 2.1 ns
- suspension-overhead: all! of two ready tasks, throughput: pass 11.6M/s → pass 13.7M/s
- serde-throughput: JSON encode, hd / Node MB/s: fail 0.13x → fail 0.17x
- serde-throughput: JSON decode, hd / Node MB/s: fail 0.16x → fail 0.19x
- text-throughput: string build, hd / Node MB/s: pass 2.26x → pass 2.68x

## Pillar 1

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| edit-latency | p50 check after an edit | 31 ms | ≤ 50 ms | PASS |  |
| edit-latency | p95 check after an edit | 34 ms | ≤ 200 ms | PASS | Timing change ≤10%: noise. |
| cold-check | median cold check, 10k lines | 180 ms | ≤ 1000 ms | PASS | Timing change ≤10%: noise. |
| test-latency | median edit-then-test | 91 ms | ≤ 300 ms | PASS | Timing change ≤10%: noise. |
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
| pathological | overlapping-from: time at 4x | 132 ms | ≤ 2000 ms | PASS |  |
| pathological | overlapping-from: peak RSS at 4x | 94.2 MB | ≤ 200.0 MB | PASS |  |
| pathological | overlapping-from: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 105 → 132 ms, start-up 102 ms |
| pathological | deep-blocks: time at 4x | 102 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-blocks: peak RSS at 4x | 84.3 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-blocks: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 97 → 102 ms, start-up 102 ms |
| pathological | deep-parens: time at 4x | 96 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-parens: peak RSS at 4x | 84.1 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-parens: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 99 → 96 ms, start-up 102 ms |
| pathological | method-chain: time at 4x | 92 ms | ≤ 2000 ms | PASS |  |
| pathological | method-chain: peak RSS at 4x | 90.4 MB | ≤ 200.0 MB | PASS |  |
| pathological | method-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 101 → 92 ms, start-up 102 ms |
| pathological | iterator-chain: time at 4x | 98 ms | ≤ 2000 ms | PASS |  |
| pathological | iterator-chain: peak RSS at 4x | 81.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | iterator-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 98 → 98 ms, start-up 102 ms |
| pathological | wide-list-literal: time at 4x | 114 ms | ≤ 2000 ms | PASS |  |
| pathological | wide-list-literal: peak RSS at 4x | 90.0 MB | ≤ 200.0 MB | PASS |  |
| pathological | wide-list-literal: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 105 → 114 ms, start-up 102 ms |
| pathological | large-enum-match: time at 4x | 98 ms | ≤ 2000 ms | PASS |  |
| pathological | large-enum-match: peak RSS at 4x | 88.1 MB | ≤ 200.0 MB | PASS |  |
| pathological | large-enum-match: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 100 → 98 ms, start-up 102 ms |
| pathological | deep-generic: time at 4x | 102 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-generic: peak RSS at 4x | 84.2 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-generic: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 99 → 102 ms, start-up 102 ms |
| pathological | question-chain: time at 4x | 101 ms | ≤ 2000 ms | PASS |  |
| pathological | question-chain: peak RSS at 4x | 88.2 MB | ≤ 200.0 MB | PASS |  |
| pathological | question-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 101 → 101 ms, start-up 102 ms |
| pathological | big-file: time at 4x | 183 ms | ≤ 2000 ms | PASS |  |
| pathological | big-file: peak RSS at 4x | 124.2 MB | ≤ 200.0 MB | PASS |  |
| pathological | big-file: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 135 → 183 ms, start-up 102 ms |
| scale | fn-items check | 4.03x | ≤ 5x | PASS | hashes 168391 → 679316 (4.03x, limit 5.00x) |
| scale | fn-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 24500 → 98000 (4.00x, limit 5.00x) |
| scale | fn-items build | 4.02x | ≤ 5x | PASS | hashes 557640 → 2241652 (4.02x, limit 5.00x) |
| scale | bang-chain check | 4.03x | ≤ 5x | PASS | hashes 162859 → 656582 (4.03x, limit 5.00x) |
| scale | bang-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 20500 → 82000 (4.00x, limit 5.00x) |
| scale | bang-chain build | 4.02x | ≤ 5x | PASS | hashes 505363 → 2033469 (4.02x, limit 5.00x) |
| scale | struct-items check | 4.07x | ≤ 5x | PASS | hashes 168217 → 683940 (4.07x, limit 5.00x) |
| scale | struct-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 48000 → 192000 (4.00x, limit 5.00x) |
| scale | struct-items build | 4.01x | ≤ 5x | PASS | hashes 730188 → 2928588 (4.01x, limit 5.00x) |
| scale | enum-items check | 4.07x | ≤ 5x | PASS | hashes 446633 → 1818054 (4.07x, limit 5.00x) |
| scale | enum-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 94000 → 376000 (4.00x, limit 5.00x) |
| scale | enum-items build | 4.03x | ≤ 5x | PASS | hashes 1563348 → 6295016 (4.03x, limit 5.00x) |
| scale | trait-items check | 4.04x | ≤ 5x | PASS | hashes 831126 → 3361629 (4.04x, limit 5.00x) |
| scale | trait-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 90000 → 360000 (4.00x, limit 5.00x) |
| scale | trait-items build | 4.03x | ≤ 5x | PASS | hashes 1882403 → 7588580 (4.03x, limit 5.00x) |
| scale | impl-methods check | 4.12x | ≤ 5x | PASS | hashes 237339 → 978924 (4.12x, limit 5.00x) |
| scale | impl-methods fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 34000 → 136000 (4.00x, limit 5.00x) |
| scale | impl-methods build | 4.05x | ≤ 5x | PASS | hashes 821866 → 3325170 (4.05x, limit 5.00x) |
| scale | traits-of-one-struct check | 4.08x | ≤ 5x | PASS | hashes 598186 → 2441402 (4.08x, limit 5.00x) |
| scale | traits-of-one-struct fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 58500 → 234000 (4.00x, limit 5.00x) |
| scale | traits-of-one-struct build | 4.05x | ≤ 5x | PASS | hashes 1244710 → 5042804 (4.05x, limit 5.00x) |
| scale | impls-of-one-trait check | 4.06x | ≤ 5x | PASS | hashes 531016 → 2156412 (4.06x, limit 5.00x) |
| scale | impls-of-one-trait fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 58500 → 234000 (4.00x, limit 5.00x) |
| scale | impls-of-one-trait build | 4.03x | ≤ 5x | PASS | hashes 1634853 → 6587596 (4.03x, limit 5.00x) |
| scale | operator-impls check | 4.04x | ≤ 5x | PASS | hashes 656639 → 2655178 (4.04x, limit 5.00x) |
| scale | operator-impls fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 92000 → 368000 (4.00x, limit 5.00x) |
| scale | operator-impls build | 4.02x | ≤ 5x | PASS | hashes 1622057 → 6528346 (4.02x, limit 5.00x) |
| scale | derive-items check | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | derive-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 82000 → 328000 (4.00x, limit 5.00x) |
| scale | derive-items build | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | dyn-values check | 4.04x | ≤ 5x | PASS | hashes 719332 → 2902542 (4.04x, limit 5.00x) |
| scale | dyn-values fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 62000 → 248000 (4.00x, limit 5.00x) |
| scale | dyn-values build | 4.01x | ≤ 5x | PASS | hashes 2339042 → 9370598 (4.01x, limit 5.00x) |
| scale | consts check | 4.07x | ≤ 5x | PASS | hashes 45878 → 186569 (4.07x, limit 5.00x) |
| scale | consts fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | consts build | 4.01x | ≤ 5x | PASS | hashes 291630 → 1168271 (4.01x, limit 5.00x) |
| scale | local-items check | 4.05x | ≤ 5x | PASS | hashes 500058 → 2025071 (4.05x, limit 5.00x) |
| scale | local-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 79500 → 318000 (4.00x, limit 5.00x) |
| scale | local-items build | 4.02x | ≤ 5x | PASS | hashes 1463164 → 5888061 (4.02x, limit 5.00x) |
| scale | syntax-items check | 4.00x | ≤ 5x | PASS | item_body_checks 1700 → 6800 (4.00x, limit 5.00x) |
| scale | syntax-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 319800 → 1279200 (4.00x, limit 5.00x) |
| scale | syntax-items build | 4.00x | ≤ 5x | PASS | item_body_checks 1700 → 6800 (4.00x, limit 5.00x) |
| scale | struct-chain check | 4.05x | ≤ 5x | PASS | hashes 126630 → 513285 (4.05x, limit 5.00x) |
| scale | struct-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 21000 → 84000 (4.00x, limit 5.00x) |
| scale | struct-chain-values check | 4.02x | ≤ 5x | PASS | hashes 100363 → 403760 (4.02x, limit 5.00x) |
| scale | struct-chain-values fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | struct-chain-values build | 4.00x | ≤ 5x | PASS | scope_probes 4900 → 19600 (4.00x, limit 5.00x) |
| scale | modules check | 4.01x | ≤ 5x | PASS | hashes 814127 → 3265267 (4.01x, limit 5.00x) |
| scale | modules fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 36000 → 144000 (4.00x, limit 5.00x) |
| scale | modules build | 4.02x | ≤ 5x | PASS | hashes 1211390 → 4872921 (4.02x, limit 5.00x) |
| scale | use-names check | 4.02x | ≤ 5x | PASS | hashes 173745 → 699241 (4.02x, limit 5.00x) |
| scale | use-names fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 36000 → 144000 (4.00x, limit 5.00x) |
| scale | use-names build | 4.00x | ≤ 5x | PASS | hashes 565352 → 2264164 (4.00x, limit 5.00x) |
| scale | generic-fns check | 4.00x | ≤ 5x | PASS | scope_probes 9500 → 38000 (4.00x, limit 5.00x) |
| scale | generic-fns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 41500 → 166000 (4.00x, limit 5.00x) |
| scale | generic-fns build | 4.01x | ≤ 5x | PASS | hashes 1036504 → 4155032 (4.01x, limit 5.00x) |
| scale | generic-params check | 4.00x | ≤ 5x | PASS | scope_probes 800 → 3200 (4.00x, limit 5.00x) |
| scale | generic-params fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 2500 → 10000 (4.00x, limit 5.00x) |
| scale | generic-params build | 4.15x | ≤ 5x | PASS | hashes 25226 → 104797 (4.15x, limit 5.00x) |
| scale | param-bounds check | 4.00x | ≤ 5x | PASS | scope_probes 1200 → 4800 (4.00x, limit 5.00x) |
| scale | param-bounds fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 7100 → 28400 (4.00x, limit 5.00x) |
| scale | param-bounds build | 4.09x | ≤ 5x | PASS | hashes 58380 → 238650 (4.09x, limit 5.00x) |
| scale | type-defaults check | 4.01x | ≤ 5x | PASS | hashes 1019424 → 4092185 (4.01x, limit 5.00x) |
| scale | type-defaults fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 118000 → 472000 (4.00x, limit 5.00x) |
| scale | type-defaults build | 4.02x | ≤ 5x | PASS | hashes 2209816 → 8887255 (4.02x, limit 5.00x) |
| scale | alias-chain check | 4.00x | ≤ 5x | PASS | scope_probes 6000 → 24000 (4.00x, limit 5.00x) |
| scale | alias-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 9200 → 36800 (4.00x, limit 5.00x) |
| scale | alias-chain build | 4.00x | ≤ 5x | PASS | scope_probes 6000 → 24000 (4.00x, limit 5.00x) |
| scale | row-chain check | 4.04x | ≤ 5x | PASS | hashes 193950 → 782671 (4.04x, limit 5.00x) |
| scale | row-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 35000 → 140000 (4.00x, limit 5.00x) |
| scale | row-chain build | 4.02x | ≤ 5x | PASS | hashes 618319 → 2485450 (4.02x, limit 5.00x) |
| scale | row-traits check | 4.00x | ≤ 5x | PASS | scope_probes 2200 → 8800 (4.00x, limit 5.00x) |
| scale | row-traits fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 7400 → 29600 (4.00x, limit 5.00x) |
| scale | row-traits build | 4.00x | ≤ 5x | PASS | scope_probes 2200 → 8800 (4.00x, limit 5.00x) |
| scale | closures check | 4.00x | ≤ 5x | PASS | scope_probes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | closures fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 28000 → 112000 (4.00x, limit 5.00x) |
| scale | closures build | 4.00x | ≤ 5x | PASS | scope_probes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | generic-local-fns check | 4.03x | ≤ 5x | PASS | hashes 216340 → 872082 (4.03x, limit 5.00x) |
| scale | generic-local-fns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 42000 → 168000 (4.00x, limit 5.00x) |
| scale | generic-local-fns build | 4.01x | ≤ 5x | PASS | hashes 1184977 → 4753478 (4.01x, limit 5.00x) |
| scale | let-statements check | 4.10x | ≤ 5x | PASS | hashes 32462 → 133040 (4.10x, limit 5.00x) |
| scale | let-statements fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 20000 → 80000 (4.00x, limit 5.00x) |
| scale | let-statements build | 4.10x | ≤ 5x | PASS | hashes 285971 → 1172021 (4.10x, limit 5.00x) |
| scale | matches check | 4.00x | ≤ 5x | PASS | hashes 92649 → 370782 (4.00x, limit 5.00x) |
| scale | matches fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 47000 → 188000 (4.00x, limit 5.00x) |
| scale | matches build | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | enum-arms check | 4.14x | ≤ 5x | PASS | hashes 52914 → 219125 (4.14x, limit 5.00x) |
| scale | enum-arms fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 22500 → 90000 (4.00x, limit 5.00x) |
| scale | enum-arms build | 4.03x | ≤ 5x | PASS | hashes 232693 → 938172 (4.03x, limit 5.00x) |
| scale | tuple-patterns check | 4.04x | ≤ 5x | PASS | hashes 89005 → 359853 (4.04x, limit 5.00x) |
| scale | tuple-patterns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 27500 → 110000 (4.00x, limit 5.00x) |
| scale | tuple-patterns build | 4.01x | ≤ 5x | PASS | hashes 463082 → 1856345 (4.01x, limit 5.00x) |
| scale | range-patterns check | 4.03x | ≤ 5x | PASS | hashes 227569 → 916848 (4.03x, limit 5.00x) |
| scale | range-patterns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 59000 → 236000 (4.00x, limit 5.00x) |
| scale | range-patterns build | 4.01x | ≤ 5x | PASS | hashes 975006 → 3912215 (4.01x, limit 5.00x) |
| scale | wide-struct check | 4.18x | ≤ 5x | PASS | hashes 38836 → 162182 (4.18x, limit 5.00x) |
| scale | wide-struct fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 27000 → 108000 (4.00x, limit 5.00x) |
| scale | wide-struct build | 4.01x | ≤ 5x | PASS | hashes 273457 → 1097670 (4.01x, limit 5.00x) |
| scale | call-args check | 4.14x | ≤ 5x | PASS | hashes 4048 → 16741 (4.14x, limit 5.00x) |
| scale | call-args fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 2400 → 9600 (4.00x, limit 5.00x) |
| scale | call-args build | 4.03x | ≤ 5x | PASS | hashes 24071 → 96890 (4.03x, limit 5.00x) |
| scale | binary-chain check | 4.00x | ≤ 5x | PASS | lexed_bytes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | binary-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | binary-chain build | 4.04x | ≤ 5x | PASS | hashes 36480 → 147297 (4.04x, limit 5.00x) |
| scale | interpolation check | 4.00x | ≤ 5x | PASS | lexed_bytes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | interpolation fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | interpolation build | 4.03x | ≤ 5x | PASS | hashes 4509363 → 18189947 (4.03x, limit 5.00x) |
| scale | list-literal check | 4.00x | ≤ 5x | PASS | join_work 500 → 2000 (4.00x, limit 5.00x) |
| scale | list-literal fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 6000 → 24000 (4.00x, limit 5.00x) |
| scale | list-literal build | 4.10x | ≤ 5x | PASS | hashes 60645 → 248756 (4.10x, limit 5.00x) |
| scale | method-chain check | 4.00x | ≤ 5x | PASS | trait_lookup 500 → 2000 (4.00x, limit 5.00x) |
| scale | method-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 8000 → 32000 (4.00x, limit 5.00x) |
| scale | method-chain build | 4.00x | ≤ 5x | PASS | trait_lookup 500 → 2000 (4.00x, limit 5.00x) |
| scale | pipe-chain check | 4.01x | ≤ 5x | PASS | hashes 15435 → 61946 (4.01x, limit 5.00x) |
| scale | pipe-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 3500 → 14000 (4.00x, limit 5.00x) |
| scale | pipe-chain build | 4.00x | ≤ 5x | PASS | scope_probes 500 → 2000 (4.00x, limit 5.00x) |
| scale | question-chain check | 4.00x | ≤ 5x | PASS | hashes 40448 → 161949 (4.00x, limit 5.00x) |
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
| scale | option-nest check | 4.26x | ≤ 5x | PASS | hashes 1724 → 7342 (4.26x, limit 5.00x) |
| scale | option-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | option-nest build | 4.10x | ≤ 5x | PASS | hashes 13299 → 54523 (4.10x, limit 5.00x) |
| scale | list-type-nest check | 4.21x | ≤ 5x | PASS | hashes 1182 → 4980 (4.21x, limit 5.00x) |
| scale | list-type-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | list-type-nest build | 4.02x | ≤ 5x | PASS | hashes 6010 → 24164 (4.02x, limit 5.00x) |
| scale | generic-nest check | 4.31x | ≤ 5x | PASS | hashes 1588 → 6840 (4.31x, limit 5.00x) |
| scale | generic-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-nest build | 4.98x | ≤ 5x | PASS | hashes 7647 → 38097 (4.98x, limit 5.00x) |
| scale | paren-nest check | 3.67x | ≤ 5x | PASS | allocs 328 → 1203 (3.67x, limit 5.00x) |
| scale | paren-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | paren-nest build | 3.81x | ≤ 5x | PASS | allocs 878 → 3342 (3.81x, limit 5.00x) |
| scale | arith-nest check | 4.27x | ≤ 5x | PASS | hashes 419 → 1791 (4.27x, limit 5.00x) |
| scale | arith-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | arith-nest build | 4.17x | ≤ 5x | PASS | hashes 7549 → 31504 (4.17x, limit 5.00x) |
| scale | bool-nest check | 3.96x | ≤ 5x | PASS | hashes 377 → 1492 (3.96x, limit 5.00x) |
| scale | bool-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | bool-nest build | 4.08x | ≤ 5x | PASS | use_facts 997 → 4069 (4.08x, limit 5.00x) |
| scale | bit-nest check | 4.00x | ≤ 5x | PASS | lexed_bytes 512 → 2048 (4.00x, limit 5.00x) |
| scale | bit-nest fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 512 → 2048 (4.00x, limit 5.00x) |
| scale | bit-nest build | 4.24x | ≤ 5x | PASS | hashes 11162 → 47329 (4.24x, limit 5.00x) |
| scale | tuple-nest check | 4.07x | ≤ 5x | PASS | hashes 1911 → 7779 (4.07x, limit 5.00x) |
| scale | tuple-nest fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 336 → 1344 (4.00x, limit 5.00x) |
| scale | tuple-nest build | 4.02x | ≤ 5x | PASS | hashes 13143 → 52775 (4.02x, limit 5.00x) |
| scale | tuple-nest-string check | 4.04x | ≤ 5x | PASS | hashes 1932 → 7802 (4.04x, limit 5.00x) |
| scale | tuple-nest-string fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 384 → 1536 (4.00x, limit 5.00x) |
| scale | tuple-nest-string build | 4.31x | ≤ 5x | PASS | control 406 → 1750 (4.31x, limit 5.00x) |
| scale | if-expr-nest check | 3.74x | ≤ 5x | PASS | hashes 319 → 1193 (3.74x, limit 5.00x) |
| scale | if-expr-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | if-expr-nest build | 3.84x | ≤ 5x | PASS | use_facts 728 → 2792 (3.84x, limit 5.00x) |
| scale | call-nest check | 3.84x | ≤ 5x | PASS | hashes 524 → 2014 (3.84x, limit 5.00x) |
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
| fmt | hd fmt, 10k lines | 26 ms | ≤ 200 ms | PASS |  |
| fmt | second hd fmt changes nothing | no change | idempotent | PASS |  |
| check-cost | checked run time / unchecked run time | 1.98x | ≤ 1.30x | FAIL | checked 337 ms, unchecked 170 ms |
| dev-speed | geomean dev / optimized | 1.51x | ≤ 4.00x | PASS | fib 0.92x, sum 1.53x, string-build 1.68x, map 1.19x, sort 2.82x |
| dev-speed | worst case dev / optimized | 2.82x | ≤ 10.00x | PASS | sort |

## Pillar 2

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| resources | warm check, 10k lines: CPU time | 0.0 ms | ≤ 200 ms | PASS |  |
| resources | warm check, 10k lines: peak RSS | 26.1 MB | ≤ 50.0 MB | PASS |  |
| resources | check, small, cold | 0.17 CPU-s, 90.3 MB | completes ≤ 30 s | PASS | wall 108 ms |
| resources | check, small, warm | 0.00 CPU-s, 25.5 MB | completes ≤ 30 s | PASS | wall 7.8 ms |
| resources | test, small, cold | 0.83 CPU-s, 176.6 MB | completes ≤ 30 s | PASS | wall 462 ms |
| resources | test, small, warm | 0.02 CPU-s, 43.7 MB | completes ≤ 30 s | PASS | wall 18 ms |
| resources | build, small, cold | 0.73 CPU-s, 157.2 MB | completes ≤ 30 s | PASS | wall 406 ms |
| resources | build, small, warm | 0.00 CPU-s, 26.4 MB | completes ≤ 30 s | PASS | wall 7.9 ms |
| resources | check, 10k, cold | 0.31 CPU-s, 121.7 MB | completes ≤ 30 s | PASS | wall 183 ms |
| resources | check, 10k, warm | 0.00 CPU-s, 26.1 MB | completes ≤ 30 s | PASS | wall 8.3 ms |
| resources | test, 10k, cold | 1.27 CPU-s, 234.2 MB | completes ≤ 30 s | PASS | wall 750 ms |
| resources | test, 10k, warm | 0.06 CPU-s, 68.5 MB | completes ≤ 30 s | PASS | wall 44 ms |
| resources | build, 10k, cold | 0.72 CPU-s, 161.1 MB | completes ≤ 30 s | PASS | wall 400 ms |
| resources | build, 10k, warm | 0.00 CPU-s, 26.2 MB | completes ≤ 30 s | PASS | wall 8.9 ms |
| resources | check, 50k, cold | 1.04 CPU-s, 273.0 MB | completes ≤ 150 s | PASS | wall 567 ms |
| resources | check, 50k, warm | 0.00 CPU-s, 29.5 MB | completes ≤ 150 s | PASS | wall 13 ms |
| resources | test, 50k, cold | 3.30 CPU-s, 451.9 MB | completes ≤ 150 s | PASS | wall 2068 ms |
| resources | test, 50k, warm | 0.22 CPU-s, 129.1 MB | completes ≤ 150 s | PASS | wall 140 ms |
| resources | build, 50k, cold | 0.74 CPU-s, 173.5 MB | completes ≤ 150 s | PASS | wall 411 ms |
| resources | build, 50k, warm | 0.01 CPU-s, 31.8 MB | completes ≤ 150 s | PASS | wall 14 ms |
| long-session | RSS growth, REPL inputs 100 to 1000 | 693.8 MB | ≤ 22.0 MB | FAIL | RSS 146.0 MB at input 100, 839.8 MB at input 1000; build per input 103 ms at 50, 1178 ms at 1000; 4 KiB pages |
| startup | hd --version: wall time | 4.0 ms | ≤ 20 ms | PASS | Timing change ≤10%: noise. |
| startup | hd --version: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: peak RSS | 9.8 MB | ≤ 10.0 MB | PASS |  |
| startup | hd check empty.hd, just written: wall time | 5.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: peak RSS | 16.8 MB | ≤ 10.0 MB | FAIL |  |
| startup | hd check empty.hd, settled: wall time | 4.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: peak RSS | 17.1 MB | ≤ 10.0 MB | FAIL |  |
| concurrency | p95 latency at N = 4 vs N = 1 | 1.56x | ≤ 1.50x | FAIL | p95 100 ms at N = 1; 4 cores; total CPU 260 ms |
| concurrency | p95 latency at N = 16 vs N = 1 | 3.04x | ≤ 6.00x | PASS | p95 100 ms at N = 1; 4 cores; total CPU 680 ms |
| concurrency | total CPU growth exponent, N = 1 to 16 | 0.57 | &lt; 1.00 (sublinear) | PASS | 140 ms at N = 1, 680 ms at N = 16 |
| disk | artifacts per worktree | 0.0 MB | ≤ 10.0 MB | PASS | 10 files; HD_CACHE 17.8 MB, shared per user, not counted |
| disk | toolchain, once per machine | 35.6 MB | recorded, no target | PASS | toolchain files: /home/runner/work/hd-lang/hd-lang/target/dist/hd |
| parallel-speedup | speedup, 50k lines, 4 threads vs 1 | 2.19x | ≥ 2.40x | FAIL | by --jobs |
| cache-contention | dependency cache, 8 concurrent fetches: no corruption | intact | no corruption | PASS |  |
| cache-contention | dependency cache, 8 concurrent fetches: fetched once | 16 | ≤ 2, one check's connections | FAIL | connections to the remote |
| cache-contention | compilation cache, 8 concurrent checks: no corruption | intact | no corruption | PASS |  |
| cache-contention | compilation cache, 8 concurrent checks: written once | 241 files | the files of one check's cache | FAIL | one check alone: 36 files |
| cache-growth | cache size after 100 edits, cap 5 MB | 13.6 MB | ≤ 5.0 MB | FAIL | cap set by HD_CACHE_MAX_SIZE |
| io-per-check | source files read, warm check after one edit | 1 | ≤ 1 | PASS | 80 stat'ed; 79 source files; edited src/m039.hd |
| fetch-dedup | connections to the remote, 4 worktrees | 2 | = the first worktree's | PASS | the first worktree's: 2 |

## Pillar 3

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| proptest-perf | property cases per second | 113k/s | ≥ 100k/s | PASS | 6000 extra cases took 53 ms; hd test, median of 3 |
| proptest-perf | time to shrink a known failure | 2.0 ms | ≤ 1000 ms | PASS | shrink=500 minus shrink=0, median of 3 |
| unit-test-perf | 1,000 unit tests, warm | 55 ms | ≤ 1000 ms | PASS | the run reports 1000 of 1000 passed Timing change ≤10%: noise. |
| unit-test-perf | overhead per unit test | 0.0 ms | ≤ 1.0 ms | PASS | 100 tests: 20 ms |
| integration-test-perf | setup per integration test program | 1.1 ms | ≤ 20 ms | PASS | 10 programs: 28 ms for 21 tests, 1.4 ms per test |
| integration-test-perf | total time growth in programs | 0.599 | exponent &lt; 1 (sublinear) | PASS | beyond the 0-program run: 6.0 ms at 2, 16 ms at 10 programs |
| integration-test-perf | cost per doc test | 4.6 ms | ≤ 20 ms | PASS | 10 doc tests: 58 ms; the run reports 11 of 11 passed Timing change ≤10%: noise. |
| runtime | geomean hd / Node | 0.43x | ≤ 1.50x | PASS | 5 cases |
| runtime | fib: hd / Node | 0.76x | ≤ 3.00x | PASS | hd 6.1 ms (p10 6.1, p90 6.3), Node 8.1 ms, Python 79 ms; release build, run as hd run |
| runtime | sum: hd / Node | 0.13x | ≤ 3.00x | PASS | hd 5.4 ms (p10 5.4, p90 5.5), Node 43 ms, Python 233 ms; release build, run as hd run |
| runtime | string-build: hd / Node | 0.50x | ≤ 3.00x | PASS | hd 2.7 ms (p10 2.7, p90 2.8), Node 5.4 ms, Python 11 ms; release build, run as hd run |
| runtime | map: hd / Node | 0.71x | ≤ 3.00x | PASS | hd 4.3 ms (p10 4.2, p90 4.3), Node 6.0 ms, Python 15 ms; release build, run as hd run |
| runtime | sort: hd / Node | 0.44x | ≤ 3.00x | PASS | hd 8.3 ms (p10 8.1, p90 8.5), Node 19 ms, Python 16 ms; release build, run as hd run |
| allocations | counted loop, bytes per iteration | - | 0 allocations (&lt; 1 B/iter) | N/A | not supported by this hd: the program does not run on Node, so V8 heap statistics are out of reach, and no other allocation counter is known |
| allocations | list loop, bytes per iteration | - | 0 allocations (&lt; 1 B/iter) | N/A | not supported by this hd: the program does not run on Node, so V8 heap statistics are out of reach, and no other allocation counter is known |
| allocations | map loop, bytes per iteration | - | 0 allocations (&lt; 1 B/iter) | N/A | not supported by this hd: the program does not run on Node, so V8 heap statistics are out of reach, and no other allocation counter is known |
| allocations | iterator chain, bytes per iteration | - | ≤ 1 allocation (≤ 32 B/iter) | N/A | not supported by this hd: the program does not run on Node, so V8 heap statistics are out of reach, and no other allocation counter is known |
| size-startup-heap | tiny program, release Wasm size | - | ≤ 2048 B | N/A | not supported by this hd: the build wrote no .wasm file (release build, run as hd run) |
| size-startup-heap | tiny program, start to first output | 6.5 ms | ≤ 5.0 ms | FAIL | release build, run as hd run |
| size-startup-heap | peak heap, map: hd / Node | 0.60x | ≤ 2.00x | PASS | hd +8.6 MB, Node +14.3 MB over an empty program |
| size-startup-heap | peak heap, string-build: hd / Node | 0.17x | ≤ 2.00x | PASS | hd +3.4 MB, Node +20.0 MB over an empty program |
| host-call-overhead | Console println, per call | 2.4 µs | ≤ 1.0 µs | FAIL | 100000 calls; release build, run as hd run Timing change ≤10%: noise. |
| host-call-overhead | Fs read_text!, per call | 9.3 µs | ≤ 10 µs | PASS | 10000 calls; release build, run as hd run Timing change ≤10%: noise. |
| host-call-overhead | serde boundary (list_dir!), per call | 16 µs | ≤ 5.0 µs | FAIL | 10000 calls; release build, run as hd run |
| suspension-overhead | await of a ready value, per await | 2.1 ns | ≤ 100 ns | PASS | 2.1 ns per iteration; release build, run as hd run |
| suspension-overhead | all! of two ready tasks, throughput | 13.7M/s | ≥ 1.0M/s | PASS | 146 ns per iteration; release build, run as hd run |
| suspension-overhead | race! of two ready tasks, throughput | 10.3M/s | ≥ 1.0M/s | PASS | 194 ns per iteration; release build, run as hd run |
| serde-throughput | JSON encode, hd / Node MB/s | 0.17x | ≥ 0.50x | FAIL | hd 102 MB/s (45488 B document), Node 619 MB/s; release build, run as hd run |
| serde-throughput | JSON decode, hd / Node MB/s | 0.19x | ≥ 0.50x | FAIL | hd 43 MB/s (45488 B document), Node 230 MB/s; release build, run as hd run |
| text-throughput | string build, hd / Node MB/s | 2.68x | ≥ 0.50x | PASS | hd 384 MB/s, Node 143 MB/s; 100000 words, 1088890 bytes per text; hd StringBuilder, Node Array.join; release build, run as hd run |
| text-throughput | split, hd / Node MB/s | 0.86x | ≥ 0.50x | PASS | hd 409 MB/s, Node 474 MB/s; 100000 words, 1088890 bytes per text; release build, run as hd run |
| text-throughput | regex find_all, hd / Node MB/s | 0.55x | ≥ 0.50x | PASS | hd 65 MB/s, Node 117 MB/s; 100000 words, 1088890 bytes per text; release build, run as hd run |
| dead-code | Wasm bytes per 1,000 lines | - | ≤ 10240 B | FAIL | the build wrote no file to measure (release build, run as hd run) |
| dead-code | no unused std in the program | - | none | FAIL | the build wrote no file to measure (release build, run as hd run) |
| long-run-memory | RSS growth after warm-up, 1 min | 0.0 MB | ≤ 10.0 MB | PASS | 17434000 requests; RSS 36.4 MB after warm-up, 36.4 MB at the end; release build, run as hd run |

## Correctness gate

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| conformance | pass rate, known failures excluded | 100.0% | ≥ 100.0% | PASS | 9931 of 9931 unlisted cases passed |
| conformance | listed known failures | 0 | ≤ 0 | PASS | KNOWN_FAILURES.tsv |
| incremental-soundness | incremental equals clean, after each edit | 100.0% | ≥ 100.0% | PASS | 20 of 20 runs matched over 16 edits |

## Recent runs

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
- [2026-11-23T04](daily/2026-11-23T04.json)
- [2026-11-22T19](daily/2026-11-22T19.json)
- [2026-11-22T04](daily/2026-11-22T04.json)
- [2026-11-21T19](daily/2026-11-21T19.json)
- [2026-11-21T05](daily/2026-11-21T05.json)
