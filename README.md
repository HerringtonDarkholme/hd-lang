# Daily goal metrics

Finished: 2026-12-05T20:46:32.099Z. Commit: 3f70e304b33551f883e9e5061f1a7e9679deeecf.
Machine: ubuntu-latest, 4 CPUs (AMD EPYC 7763 64-Core Processor).
Compiler: target/dist/hd.

292 passed, 21 failed, 5 n/a.

Timing movements of 10% or less are flagged as noise, not regressions.

## Changed since the previous run

- edit-latency: p50 check after an edit: pass 28 ms → pass 34 ms
- edit-latency: p95 check after an edit: pass 29 ms → pass 38 ms
- cold-check: median cold check, 10k lines: pass 165 ms → pass 217 ms
- test-latency: median edit-then-test: pass 86 ms → pass 103 ms
- pathological: overlapping-from: time at 4x: pass 112 ms → pass 141 ms
- pathological: deep-blocks: time at 4x: pass 89 ms → pass 116 ms
- pathological: deep-parens: time at 4x: pass 91 ms → pass 112 ms
- pathological: method-chain: time at 4x: pass 89 ms → pass 112 ms
- pathological: iterator-chain: time at 4x: pass 96 ms → pass 122 ms
- pathological: wide-list-literal: time at 4x: pass 98 ms → pass 134 ms
- pathological: large-enum-match: time at 4x: pass 99 ms → pass 128 ms
- pathological: deep-generic: time at 4x: pass 88 ms → pass 127 ms
- pathological: question-chain: time at 4x: pass 96 ms → pass 132 ms
- pathological: big-file: time at 4x: pass 164 ms → pass 229 ms
- fmt: hd fmt, 10k lines: pass 22 ms → pass 45 ms
- check-cost: checked run time / unchecked run time: pass 0.73x → fail 2.05x
- dev-speed: geomean dev / optimized: pass 1.83x → pass 1.64x
- dev-speed: worst case dev / optimized: pass 3.61x → pass 2.68x
- startup: hd --version: wall time: pass 3.0 ms → pass 4.0 ms
- startup: hd check empty.hd, just written: wall time: pass 4.0 ms → pass 5.0 ms
- startup: hd check empty.hd, settled: wall time: pass 4.0 ms → pass 5.0 ms
- proptest-perf: property cases per second: pass 125k/s → fail 86k/s
- proptest-perf: time to shrink a known failure: pass 1.0 ms → pass 4.0 ms
- unit-test-perf: 1,000 unit tests, warm: pass 42 ms → pass 67 ms
- integration-test-perf: setup per integration test program: pass 1.0 ms → pass 1.2 ms
- integration-test-perf: total time growth in programs: pass 0.683 → pass 0.464
- integration-test-perf: cost per doc test: pass 4.4 ms → pass 5.4 ms
- runtime: geomean hd / Node: pass 0.54x → pass 0.45x
- runtime: sum: hd / Node: pass 0.46x → pass 0.12x
- runtime: string-build: hd / Node: pass 0.44x → pass 0.52x
- runtime: map: hd / Node: pass 0.59x → pass 0.95x
- runtime: sort: hd / Node: pass 0.49x → pass 0.43x
- size-startup-heap: tiny program, start to first output: pass 4.0 ms → pass 5.0 ms
- size-startup-heap: peak heap, map: hd / Node: pass 0.52x → pass 0.65x
- host-call-overhead: Console println, per call: fail 1.1 µs → fail 3.8 µs
- host-call-overhead: Fs read_text!, per call: pass 3.1 µs → pass 9.4 µs
- host-call-overhead: serde boundary (list_dir!), per call: fail 7.2 µs → fail 19 µs
- suspension-overhead: await of a ready value, per await: pass 0.00 ns → pass 5.0 ns
- suspension-overhead: all! of two ready tasks, throughput: pass 14.3M/s → pass 11.4M/s
- suspension-overhead: race! of two ready tasks, throughput: pass 10.5M/s → pass 7.7M/s
- serde-throughput: JSON decode, hd / Node MB/s: fail 0.26x → fail 0.22x
- text-throughput: string build, hd / Node MB/s: pass 5.74x → pass 2.91x
- text-throughput: split, hd / Node MB/s: pass 0.70x → pass 1.47x
- text-throughput: regex find_all, hd / Node MB/s: fail 0.46x → pass 0.51x
- conformance: pass rate, known failures excluded: fail 100.0% → pass 100.0%

## Pillar 1

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| edit-latency | p50 check after an edit | 34 ms | ≤ 50 ms | PASS |  |
| edit-latency | p95 check after an edit | 38 ms | ≤ 200 ms | PASS |  |
| cold-check | median cold check, 10k lines | 217 ms | ≤ 1000 ms | PASS |  |
| test-latency | median edit-then-test | 103 ms | ≤ 300 ms | PASS |  |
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
| pathological | overlapping-from: time at 4x | 141 ms | ≤ 2000 ms | PASS |  |
| pathological | overlapping-from: peak RSS at 4x | 92.1 MB | ≤ 200.0 MB | PASS |  |
| pathological | overlapping-from: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 122.0 → 141.0 ms, start-up 120.0 ms |
| pathological | deep-blocks: time at 4x | 116 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-blocks: peak RSS at 4x | 86.3 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-blocks: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 118.0 → 116.0 ms, start-up 120.0 ms |
| pathological | deep-parens: time at 4x | 112 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-parens: peak RSS at 4x | 84.2 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-parens: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 119.0 → 112.0 ms, start-up 120.0 ms |
| pathological | method-chain: time at 4x | 112 ms | ≤ 2000 ms | PASS |  |
| pathological | method-chain: peak RSS at 4x | 88.4 MB | ≤ 200.0 MB | PASS |  |
| pathological | method-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 117.0 → 112.0 ms, start-up 120.0 ms |
| pathological | iterator-chain: time at 4x | 122 ms | ≤ 2000 ms | PASS |  |
| pathological | iterator-chain: peak RSS at 4x | 86.3 MB | ≤ 200.0 MB | PASS |  |
| pathological | iterator-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 111.0 → 122.0 ms, start-up 120.0 ms |
| pathological | wide-list-literal: time at 4x | 134 ms | ≤ 2000 ms | PASS |  |
| pathological | wide-list-literal: peak RSS at 4x | 92.0 MB | ≤ 200.0 MB | PASS |  |
| pathological | wide-list-literal: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 126.0 → 134.0 ms, start-up 120.0 ms |
| pathological | large-enum-match: time at 4x | 128 ms | ≤ 2000 ms | PASS |  |
| pathological | large-enum-match: peak RSS at 4x | 87.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | large-enum-match: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 121.0 → 128.0 ms, start-up 120.0 ms |
| pathological | deep-generic: time at 4x | 127 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-generic: peak RSS at 4x | 84.2 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-generic: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 114.0 → 127.0 ms, start-up 120.0 ms |
| pathological | question-chain: time at 4x | 132 ms | ≤ 2000 ms | PASS |  |
| pathological | question-chain: peak RSS at 4x | 90.2 MB | ≤ 200.0 MB | PASS |  |
| pathological | question-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 111.0 → 132.0 ms, start-up 120.0 ms |
| pathological | big-file: time at 4x | 229 ms | ≤ 2000 ms | PASS |  |
| pathological | big-file: peak RSS at 4x | 128.3 MB | ≤ 200.0 MB | PASS |  |
| pathological | big-file: growth exponent | 1.21 | ≤ 1.30 | PASS | 2x→4x; 167.0 → 229.0 ms, start-up 120.0 ms |
| scale | fn-items check | 4.04x | ≤ 5x | PASS | hashes 167921 → 679037 (4.04x, limit 5.00x) |
| scale | fn-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 24500 → 98000 (4.00x, limit 5.00x) |
| scale | fn-items build | 4.02x | ≤ 5x | PASS | hashes 525544 → 2111260 (4.02x, limit 5.00x) |
| scale | bang-chain check | 4.04x | ≤ 5x | PASS | hashes 162393 → 656360 (4.04x, limit 5.00x) |
| scale | bang-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 20500 → 82000 (4.00x, limit 5.00x) |
| scale | bang-chain build | 4.02x | ≤ 5x | PASS | hashes 474684 → 1910406 (4.02x, limit 5.00x) |
| scale | struct-items check | 4.07x | ≤ 5x | PASS | hashes 168051 → 683191 (4.07x, limit 5.00x) |
| scale | struct-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 48000 → 192000 (4.00x, limit 5.00x) |
| scale | struct-items build | 4.01x | ≤ 5x | PASS | hashes 692784 → 2775208 (4.01x, limit 5.00x) |
| scale | enum-items check | 4.07x | ≤ 5x | PASS | hashes 446462 → 1817501 (4.07x, limit 5.00x) |
| scale | enum-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 94000 → 376000 (4.00x, limit 5.00x) |
| scale | enum-items build | 4.03x | ≤ 5x | PASS | hashes 1447066 → 5828463 (4.03x, limit 5.00x) |
| scale | trait-items check | 4.04x | ≤ 5x | PASS | hashes 832356 → 3361432 (4.04x, limit 5.00x) |
| scale | trait-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 90000 → 360000 (4.00x, limit 5.00x) |
| scale | trait-items build | 4.03x | ≤ 5x | PASS | hashes 1799057 → 7252222 (4.03x, limit 5.00x) |
| scale | impl-methods check | 4.13x | ≤ 5x | PASS | hashes 237271 → 979007 (4.13x, limit 5.00x) |
| scale | impl-methods fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 34000 → 136000 (4.00x, limit 5.00x) |
| scale | impl-methods build | 4.05x | ≤ 5x | PASS | hashes 765090 → 3097280 (4.05x, limit 5.00x) |
| scale | traits-of-one-struct check | 4.07x | ≤ 5x | PASS | hashes 599749 → 2440795 (4.07x, limit 5.00x) |
| scale | traits-of-one-struct fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 58500 → 234000 (4.00x, limit 5.00x) |
| scale | traits-of-one-struct build | 4.05x | ≤ 5x | PASS | hashes 1185834 → 4801510 (4.05x, limit 5.00x) |
| scale | impls-of-one-trait check | 4.04x | ≤ 5x | PASS | hashes 533201 → 2156112 (4.04x, limit 5.00x) |
| scale | impls-of-one-trait fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 58500 → 234000 (4.00x, limit 5.00x) |
| scale | impls-of-one-trait build | 4.03x | ≤ 5x | PASS | hashes 1511931 → 6087580 (4.03x, limit 5.00x) |
| scale | operator-impls check | 4.04x | ≤ 5x | PASS | hashes 657992 → 2655613 (4.04x, limit 5.00x) |
| scale | operator-impls fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 92000 → 368000 (4.00x, limit 5.00x) |
| scale | operator-impls build | 4.02x | ≤ 5x | PASS | hashes 1549658 → 6232864 (4.02x, limit 5.00x) |
| scale | derive-items check | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | derive-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 82000 → 328000 (4.00x, limit 5.00x) |
| scale | derive-items build | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | dyn-values check | 4.03x | ≤ 5x | PASS | hashes 720762 → 2902001 (4.03x, limit 5.00x) |
| scale | dyn-values fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 62000 → 248000 (4.00x, limit 5.00x) |
| scale | dyn-values build | 4.02x | ≤ 5x | PASS | hashes 2266223 → 9106128 (4.02x, limit 5.00x) |
| scale | consts check | 4.08x | ≤ 5x | PASS | hashes 45814 → 186859 (4.08x, limit 5.00x) |
| scale | consts fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | consts build | 4.00x | ≤ 5x | PASS | hashes 280174 → 1121507 (4.00x, limit 5.00x) |
| scale | local-items check | 4.06x | ≤ 5x | PASS | hashes 499371 → 2025044 (4.06x, limit 5.00x) |
| scale | local-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 79500 → 318000 (4.00x, limit 5.00x) |
| scale | local-items build | 4.03x | ≤ 5x | PASS | hashes 1380172 → 5558720 (4.03x, limit 5.00x) |
| scale | syntax-items check | 4.00x | ≤ 5x | PASS | item_body_checks 1700 → 6800 (4.00x, limit 5.00x) |
| scale | syntax-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 319800 → 1279200 (4.00x, limit 5.00x) |
| scale | syntax-items build | 4.00x | ≤ 5x | PASS | item_body_checks 1700 → 6800 (4.00x, limit 5.00x) |
| scale | struct-chain check | 4.07x | ≤ 5x | PASS | hashes 126225 → 513222 (4.07x, limit 5.00x) |
| scale | struct-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 21000 → 84000 (4.00x, limit 5.00x) |
| scale | struct-chain-values check | 4.04x | ≤ 5x | PASS | hashes 99699 → 403019 (4.04x, limit 5.00x) |
| scale | struct-chain-values fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | struct-chain-values build | 4.00x | ≤ 5x | PASS | scope_probes 4900 → 19600 (4.00x, limit 5.00x) |
| scale | modules check | 4.01x | ≤ 5x | PASS | hashes 814898 → 3269311 (4.01x, limit 5.00x) |
| scale | modules fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 36000 → 144000 (4.00x, limit 5.00x) |
| scale | modules build | 4.02x | ≤ 5x | PASS | hashes 1177721 → 4739761 (4.02x, limit 5.00x) |
| scale | use-names check | 4.02x | ≤ 5x | PASS | hashes 174087 → 699363 (4.02x, limit 5.00x) |
| scale | use-names fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 36000 → 144000 (4.00x, limit 5.00x) |
| scale | use-names build | 4.01x | ≤ 5x | PASS | hashes 532036 → 2133159 (4.01x, limit 5.00x) |
| scale | generic-fns check | 4.00x | ≤ 5x | PASS | scope_probes 9500 → 38000 (4.00x, limit 5.00x) |
| scale | generic-fns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 41500 → 166000 (4.00x, limit 5.00x) |
| scale | generic-fns build | 4.00x | ≤ 5x | PASS | hashes 947659 → 3794223 (4.00x, limit 5.00x) |
| scale | generic-params check | 4.00x | ≤ 5x | PASS | scope_probes 800 → 3200 (4.00x, limit 5.00x) |
| scale | generic-params fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 2500 → 10000 (4.00x, limit 5.00x) |
| scale | generic-params build | 4.15x | ≤ 5x | PASS | hashes 24171 → 100413 (4.15x, limit 5.00x) |
| scale | param-bounds check | 4.02x | ≤ 5x | PASS | hashes 48713 → 195813 (4.02x, limit 5.00x) |
| scale | param-bounds fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 7100 → 28400 (4.00x, limit 5.00x) |
| scale | param-bounds build | 4.12x | ≤ 5x | PASS | hashes 58246 → 239896 (4.12x, limit 5.00x) |
| scale | type-defaults check | 4.00x | ≤ 5x | PASS | hashes 1021901 → 4091500 (4.00x, limit 5.00x) |
| scale | type-defaults fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 118000 → 472000 (4.00x, limit 5.00x) |
| scale | type-defaults build | 4.02x | ≤ 5x | PASS | hashes 2119129 → 8519746 (4.02x, limit 5.00x) |
| scale | alias-chain check | 4.00x | ≤ 5x | PASS | scope_probes 6000 → 24000 (4.00x, limit 5.00x) |
| scale | alias-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 9200 → 36800 (4.00x, limit 5.00x) |
| scale | alias-chain build | 4.00x | ≤ 5x | PASS | scope_probes 6000 → 24000 (4.00x, limit 5.00x) |
| scale | row-chain check | 4.04x | ≤ 5x | PASS | hashes 193711 → 782059 (4.04x, limit 5.00x) |
| scale | row-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 35000 → 140000 (4.00x, limit 5.00x) |
| scale | row-chain build | 4.02x | ≤ 5x | PASS | hashes 580331 → 2332126 (4.02x, limit 5.00x) |
| scale | row-traits check | 4.00x | ≤ 5x | PASS | scope_probes 2200 → 8800 (4.00x, limit 5.00x) |
| scale | row-traits fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 7400 → 29600 (4.00x, limit 5.00x) |
| scale | row-traits build | 4.00x | ≤ 5x | PASS | scope_probes 2200 → 8800 (4.00x, limit 5.00x) |
| scale | closures check | 4.00x | ≤ 5x | PASS | scope_probes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | closures fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 28000 → 112000 (4.00x, limit 5.00x) |
| scale | closures build | 4.00x | ≤ 5x | PASS | scope_probes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | generic-local-fns check | 4.04x | ≤ 5x | PASS | hashes 215895 → 872653 (4.04x, limit 5.00x) |
| scale | generic-local-fns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 42000 → 168000 (4.00x, limit 5.00x) |
| scale | generic-local-fns build | 4.01x | ≤ 5x | PASS | hashes 1118620 → 4487113 (4.01x, limit 5.00x) |
| scale | let-statements check | 4.13x | ≤ 5x | PASS | hashes 32518 → 134439 (4.13x, limit 5.00x) |
| scale | let-statements fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 20000 → 80000 (4.00x, limit 5.00x) |
| scale | let-statements build | 4.11x | ≤ 5x | PASS | hashes 280044 → 1149719 (4.11x, limit 5.00x) |
| scale | matches check | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | matches fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 47000 → 188000 (4.00x, limit 5.00x) |
| scale | matches build | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | enum-arms check | 4.17x | ≤ 5x | PASS | hashes 52567 → 219455 (4.17x, limit 5.00x) |
| scale | enum-arms fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 22500 → 90000 (4.00x, limit 5.00x) |
| scale | enum-arms build | 4.03x | ≤ 5x | PASS | hashes 218373 → 880692 (4.03x, limit 5.00x) |
| scale | tuple-patterns check | 4.02x | ≤ 5x | PASS | hashes 89398 → 359751 (4.02x, limit 5.00x) |
| scale | tuple-patterns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 27500 → 110000 (4.00x, limit 5.00x) |
| scale | tuple-patterns build | 4.01x | ≤ 5x | PASS | hashes 447059 → 1791079 (4.01x, limit 5.00x) |
| scale | range-patterns check | 4.04x | ≤ 5x | PASS | hashes 227320 → 917249 (4.04x, limit 5.00x) |
| scale | range-patterns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 59000 → 236000 (4.00x, limit 5.00x) |
| scale | range-patterns build | 4.01x | ≤ 5x | PASS | hashes 911141 → 3653751 (4.01x, limit 5.00x) |
| scale | wide-struct check | 4.17x | ≤ 5x | PASS | hashes 38890 → 162253 (4.17x, limit 5.00x) |
| scale | wide-struct fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 27000 → 108000 (4.00x, limit 5.00x) |
| scale | wide-struct build | 4.01x | ≤ 5x | PASS | hashes 259634 → 1042275 (4.01x, limit 5.00x) |
| scale | call-args check | 4.04x | ≤ 5x | PASS | hashes 4160 → 16795 (4.04x, limit 5.00x) |
| scale | call-args fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 2400 → 9600 (4.00x, limit 5.00x) |
| scale | call-args build | 4.03x | ≤ 5x | PASS | hashes 23064 → 93017 (4.03x, limit 5.00x) |
| scale | binary-chain check | 4.00x | ≤ 5x | PASS | lexed_bytes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | binary-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | binary-chain build | 4.04x | ≤ 5x | PASS | hashes 35980 → 145310 (4.04x, limit 5.00x) |
| scale | interpolation check | 4.00x | ≤ 5x | PASS | lexed_bytes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | interpolation fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | interpolation build | 4.03x | ≤ 5x | PASS | hashes 4438314 → 17905912 (4.03x, limit 5.00x) |
| scale | list-literal check | 4.00x | ≤ 5x | PASS | join_work 500 → 2000 (4.00x, limit 5.00x) |
| scale | list-literal fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 6000 → 24000 (4.00x, limit 5.00x) |
| scale | list-literal build | 4.10x | ≤ 5x | PASS | hashes 59159 → 242770 (4.10x, limit 5.00x) |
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
| scale | list-type-nest build | 4.02x | ≤ 5x | PASS | hashes 5827 → 23429 (4.02x, limit 5.00x) |
| scale | generic-nest check | 4.31x | ≤ 5x | PASS | hashes 1588 → 6840 (4.31x, limit 5.00x) |
| scale | generic-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-nest build | 4.55x | ≤ 5x | PASS | hashes 6600 → 30063 (4.55x, limit 5.00x) |
| scale | paren-nest check | 3.67x | ≤ 5x | PASS | allocs 328 → 1203 (3.67x, limit 5.00x) |
| scale | paren-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | paren-nest build | 3.80x | ≤ 5x | PASS | allocs 880 → 3342 (3.80x, limit 5.00x) |
| scale | arith-nest check | 4.01x | ≤ 5x | PASS | hashes 419 → 1679 (4.01x, limit 5.00x) |
| scale | arith-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | arith-nest build | 4.17x | ≤ 5x | PASS | hashes 7477 → 31216 (4.17x, limit 5.00x) |
| scale | bool-nest check | 3.96x | ≤ 5x | PASS | hashes 377 → 1492 (3.96x, limit 5.00x) |
| scale | bool-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | bool-nest build | 4.08x | ≤ 5x | PASS | use_facts 997 → 4069 (4.08x, limit 5.00x) |
| scale | bit-nest check | 4.11x | ≤ 5x | PASS | hashes 781 → 3208 (4.11x, limit 5.00x) |
| scale | bit-nest fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 512 → 2048 (4.00x, limit 5.00x) |
| scale | bit-nest build | 4.25x | ≤ 5x | PASS | hashes 10890 → 46241 (4.25x, limit 5.00x) |
| scale | tuple-nest check | 4.13x | ≤ 5x | PASS | hashes 1911 → 7892 (4.13x, limit 5.00x) |
| scale | tuple-nest fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 336 → 1344 (4.00x, limit 5.00x) |
| scale | tuple-nest build | 4.01x | ≤ 5x | PASS | hashes 12725 → 51047 (4.01x, limit 5.00x) |
| scale | tuple-nest-string check | 4.10x | ≤ 5x | PASS | hashes 1932 → 7915 (4.10x, limit 5.00x) |
| scale | tuple-nest-string fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 384 → 1536 (4.00x, limit 5.00x) |
| scale | tuple-nest-string build | 4.31x | ≤ 5x | PASS | control 406 → 1750 (4.31x, limit 5.00x) |
| scale | if-expr-nest check | 3.74x | ≤ 5x | PASS | hashes 319 → 1193 (3.74x, limit 5.00x) |
| scale | if-expr-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | if-expr-nest build | 3.84x | ≤ 5x | PASS | use_facts 728 → 2792 (3.84x, limit 5.00x) |
| scale | call-nest check | 3.84x | ≤ 5x | PASS | hashes 525 → 2015 (3.84x, limit 5.00x) |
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
| fmt | hd fmt, 10k lines | 45 ms | ≤ 200 ms | PASS |  |
| fmt | second hd fmt changes nothing | no change | idempotent | PASS |  |
| check-cost | checked run time / unchecked run time | 2.05x | ≤ 1.30x | FAIL | checked 380 ms, unchecked 185 ms |
| dev-speed | geomean dev / optimized | 1.64x | ≤ 4.00x | PASS | fib 1.00x, sum 1.99x, string-build 1.80x, map 1.25x, sort 2.68x |
| dev-speed | worst case dev / optimized | 2.68x | ≤ 10.00x | PASS | sort |

## Pillar 2

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| resources | warm check, 10k lines: CPU time | 0.0 ms | ≤ 200 ms | PASS |  |
| resources | warm check, 10k lines: peak RSS | 25.4 MB | ≤ 50.0 MB | PASS |  |
| resources | check, small, cold | 0.17 CPU-s, 92.4 MB | completes ≤ 30 s | PASS | wall 108 ms |
| resources | check, small, warm | 0.00 CPU-s, 25.8 MB | completes ≤ 30 s | PASS | wall 7.0 ms |
| resources | test, small, cold | 1.07 CPU-s, 177.6 MB | completes ≤ 30 s | PASS | wall 582 ms |
| resources | test, small, warm | 0.01 CPU-s, 43.8 MB | completes ≤ 30 s | PASS | wall 23 ms |
| resources | build, small, cold | 0.97 CPU-s, 161.4 MB | completes ≤ 30 s | PASS | wall 521 ms |
| resources | build, small, warm | 0.00 CPU-s, 26.0 MB | completes ≤ 30 s | PASS | wall 8.0 ms |
| resources | check, 10k, cold | 0.39 CPU-s, 122.4 MB | completes ≤ 30 s | PASS | wall 215 ms |
| resources | check, 10k, warm | 0.00 CPU-s, 25.4 MB | completes ≤ 30 s | PASS | wall 8.0 ms |
| resources | test, 10k, cold | 1.69 CPU-s, 242.3 MB | completes ≤ 30 s | PASS | wall 975 ms |
| resources | test, 10k, warm | 0.07 CPU-s, 68.0 MB | completes ≤ 30 s | PASS | wall 53 ms |
| resources | build, 10k, cold | 0.95 CPU-s, 161.3 MB | completes ≤ 30 s | PASS | wall 514 ms |
| resources | build, 10k, warm | 0.00 CPU-s, 25.6 MB | completes ≤ 30 s | PASS | wall 8.0 ms |
| resources | check, 50k, cold | 1.36 CPU-s, 273.2 MB | completes ≤ 150 s | PASS | wall 722 ms |
| resources | check, 50k, warm | 0.00 CPU-s, 31.8 MB | completes ≤ 150 s | PASS | wall 11 ms |
| resources | test, 50k, cold | 4.22 CPU-s, 441.8 MB | completes ≤ 150 s | PASS | wall 2606 ms |
| resources | test, 50k, warm | 0.28 CPU-s, 131.3 MB | completes ≤ 150 s | PASS | wall 174 ms |
| resources | build, 50k, cold | 0.98 CPU-s, 175.1 MB | completes ≤ 150 s | PASS | wall 533 ms |
| resources | build, 50k, warm | 0.01 CPU-s, 30.0 MB | completes ≤ 150 s | PASS | wall 12 ms |
| long-session | RSS growth, REPL inputs 100 to 1000 | 690.2 MB | ≤ 22.0 MB | FAIL | RSS 136.2 MB at input 100, 826.4 MB at input 1000; build per input 132 ms at 50, 1289 ms at 1000; 4 KiB pages |
| startup | hd --version: wall time | 4.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: peak RSS | 9.8 MB | ≤ 10.0 MB | PASS |  |
| startup | hd check empty.hd, just written: wall time | 5.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: peak RSS | 16.9 MB | ≤ 10.0 MB | FAIL |  |
| startup | hd check empty.hd, settled: wall time | 5.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: peak RSS | 16.6 MB | ≤ 10.0 MB | FAIL |  |
| concurrency | p95 latency at N = 4 vs N = 1 | 1.60x | ≤ 1.50x | FAIL | p95 120 ms at N = 1; 4 cores; total CPU 340 ms |
| concurrency | p95 latency at N = 16 vs N = 1 | 3.16x | ≤ 6.00x | PASS | p95 120 ms at N = 1; 4 cores; total CPU 890 ms |
| concurrency | total CPU growth exponent, N = 1 to 16 | 0.56 | &lt; 1.00 (sublinear) | PASS | 190 ms at N = 1, 890 ms at N = 16 |
| disk | artifacts per worktree | 0.0 MB | ≤ 10.0 MB | PASS | 10 files; HD_CACHE 18.2 MB, shared per user, not counted |
| disk | toolchain, once per machine | 36.2 MB | recorded, no target | PASS | toolchain files: /home/runner/work/hd-lang/hd-lang/target/dist/hd |
| parallel-speedup | speedup, 50k lines, 4 threads vs 1 | 2.27x | ≥ 2.40x | FAIL | by --jobs |
| cache-contention | dependency cache, 8 concurrent fetches: no corruption | intact | no corruption | PASS |  |
| cache-contention | dependency cache, 8 concurrent fetches: fetched once | 16 | ≤ 2, one check's connections | FAIL | connections to the remote |
| cache-contention | compilation cache, 8 concurrent checks: no corruption | intact | no corruption | PASS |  |
| cache-contention | compilation cache, 8 concurrent checks: written once | 240 files | the files of one check's cache | FAIL | one check alone: 36 files |
| cache-growth | cache size after 100 edits, cap 5 MB | 13.5 MB | ≤ 5.0 MB | FAIL | cap set by HD_CACHE_MAX_SIZE |
| io-per-check | source files read, warm check after one edit | 1 | ≤ 1 | PASS | 80 stat'ed; 79 source files; edited src/m039.hd |
| fetch-dedup | connections to the remote, 4 worktrees | 2 | = the first worktree's | PASS | the first worktree's: 2 |

## Pillar 3

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| proptest-perf | property cases per second | 86k/s | ≥ 100k/s | FAIL | 6000 extra cases took 70 ms; hd test, median of 3 |
| proptest-perf | time to shrink a known failure | 4.0 ms | ≤ 1000 ms | PASS | shrink=500 minus shrink=0, median of 3 |
| unit-test-perf | 1,000 unit tests, warm | 67 ms | ≤ 1000 ms | PASS | the run reports 1000 of 1000 passed |
| unit-test-perf | overhead per unit test | 0.0 ms | ≤ 1.0 ms | PASS | 100 tests: 22 ms |
| integration-test-perf | setup per integration test program | 1.2 ms | ≤ 20 ms | PASS | 10 programs: 33 ms for 21 tests, 1.6 ms per test |
| integration-test-perf | total time growth in programs | 0.464 | exponent &lt; 1 (sublinear) | PASS | beyond the 0-program run: 9.0 ms at 2, 19 ms at 10 programs |
| integration-test-perf | cost per doc test | 5.4 ms | ≤ 20 ms | PASS | 10 doc tests: 69 ms; the run reports 11 of 11 passed |
| runtime | geomean hd / Node | 0.45x | ≤ 1.50x | PASS | 5 cases |
| runtime | fib: hd / Node | 0.77x | ≤ 3.00x | PASS | hd 7.1 ms (p10 7.1, p90 7.2), Node 9.3 ms, Python 99 ms; release build, run as hd run |
| runtime | sum: hd / Node | 0.12x | ≤ 3.00x | PASS | hd 6.2 ms (p10 6.1, p90 6.4), Node 53 ms, Python 284 ms; release build, run as hd run |
| runtime | string-build: hd / Node | 0.52x | ≤ 3.00x | PASS | hd 3.5 ms (p10 3.4, p90 3.7), Node 6.8 ms, Python 15 ms; release build, run as hd run |
| runtime | map: hd / Node | 0.95x | ≤ 3.00x | PASS | hd 7.1 ms (p10 7.0, p90 7.2), Node 7.5 ms, Python 18 ms; release build, run as hd run |
| runtime | sort: hd / Node | 0.43x | ≤ 3.00x | PASS | hd 11 ms (p10 11, p90 11), Node 25 ms, Python 19 ms; release build, run as hd run |
| allocations | counted loop, bytes per iteration | - | 0 allocations (&lt; 1 B/iter) | N/A | not supported by this hd: the program does not run on Node, so V8 heap statistics are out of reach, and no other allocation counter is known |
| allocations | list loop, bytes per iteration | - | 0 allocations (&lt; 1 B/iter) | N/A | not supported by this hd: the program does not run on Node, so V8 heap statistics are out of reach, and no other allocation counter is known |
| allocations | map loop, bytes per iteration | - | 0 allocations (&lt; 1 B/iter) | N/A | not supported by this hd: the program does not run on Node, so V8 heap statistics are out of reach, and no other allocation counter is known |
| allocations | iterator chain, bytes per iteration | - | ≤ 1 allocation (≤ 32 B/iter) | N/A | not supported by this hd: the program does not run on Node, so V8 heap statistics are out of reach, and no other allocation counter is known |
| size-startup-heap | tiny program, release Wasm size | - | ≤ 2048 B | N/A | not supported by this hd: the build wrote no .wasm file (release build, run as hd run) |
| size-startup-heap | tiny program, start to first output | 5.0 ms | ≤ 5.0 ms | PASS | release build, run as hd run |
| size-startup-heap | peak heap, map: hd / Node | 0.65x | ≤ 2.00x | PASS | hd +9.1 MB, Node +14.1 MB over an empty program |
| size-startup-heap | peak heap, string-build: hd / Node | 0.19x | ≤ 2.00x | PASS | hd +3.8 MB, Node +19.8 MB over an empty program |
| host-call-overhead | Console println, per call | 3.8 µs | ≤ 1.0 µs | FAIL | 100000 calls; release build, run as hd run |
| host-call-overhead | Fs read_text!, per call | 9.4 µs | ≤ 10 µs | PASS | 10000 calls; release build, run as hd run |
| host-call-overhead | serde boundary (list_dir!), per call | 19 µs | ≤ 5.0 µs | FAIL | 10000 calls; release build, run as hd run |
| suspension-overhead | await of a ready value, per await | 5.0 ns | ≤ 100 ns | PASS | 5.0 ns per iteration; release build, run as hd run |
| suspension-overhead | all! of two ready tasks, throughput | 11.4M/s | ≥ 1.0M/s | PASS | 175 ns per iteration; release build, run as hd run |
| suspension-overhead | race! of two ready tasks, throughput | 7.7M/s | ≥ 1.0M/s | PASS | 260 ns per iteration; release build, run as hd run |
| serde-throughput | JSON encode, hd / Node MB/s | 0.17x | ≥ 0.50x | FAIL | hd 68 MB/s (45488 B document), Node 406 MB/s; release build, run as hd run |
| serde-throughput | JSON decode, hd / Node MB/s | 0.22x | ≥ 0.50x | FAIL | hd 37 MB/s (45488 B document), Node 168 MB/s; release build, run as hd run |
| text-throughput | string build, hd / Node MB/s | 2.91x | ≥ 0.50x | PASS | hd 335 MB/s, Node 115 MB/s; 100000 words, 1088890 bytes per text; hd StringBuilder, Node Array.join; release build, run as hd run |
| text-throughput | split, hd / Node MB/s | 1.47x | ≥ 0.50x | PASS | hd 335 MB/s, Node 227 MB/s; 100000 words, 1088890 bytes per text; release build, run as hd run |
| text-throughput | regex find_all, hd / Node MB/s | 0.51x | ≥ 0.50x | PASS | hd 50 MB/s, Node 98 MB/s; 100000 words, 1088890 bytes per text; release build, run as hd run |
| dead-code | Wasm bytes per 1,000 lines | - | ≤ 10240 B | FAIL | the build wrote no file to measure (release build, run as hd run) |
| dead-code | no unused std in the program | - | none | FAIL | the build wrote no file to measure (release build, run as hd run) |
| long-run-memory | script | - | completes | FAIL | metric worker ended before replying |

## Correctness gate

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| conformance | pass rate, known failures excluded | 100.0% | ≥ 100.0% | PASS | 9958 of 9958 unlisted cases passed |
| conformance | listed known failures | 0 | ≤ 0 | PASS | KNOWN_FAILURES.tsv |
| incremental-soundness | incremental equals clean, after each edit | 100.0% | ≥ 100.0% | PASS | 20 of 20 runs matched over 16 edits |

## Recent runs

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
- [2026-11-23T04](daily/2026-11-23T04.json)
- [2026-11-22T19](daily/2026-11-22T19.json)
- [2026-11-22T04](daily/2026-11-22T04.json)
