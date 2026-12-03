# Daily goal metrics

Finished: 2026-12-03T05:32:18.264Z. Commit: 3b19666a3db665751be73a1af79d163257dc65e3.
Machine: ubuntu-latest, 4 CPUs (AMD EPYC 9V74 80-Core Processor).
Compiler: target/dist/hd.

294 passed, 19 failed, 5 n/a.

Timing movements of 10% or less are flagged as noise, not regressions.

## Changed since the previous run

- edit-latency: p50 check after an edit: fail - → pass 24 ms
- edit-latency: p95 check after an edit: fail - → pass 25 ms
- cold-check: median cold check, 10k lines: fail - → pass 274 ms
- test-latency: median edit-then-test: fail - → pass 105 ms
- mistakes: one diagnostic with the expected code: fail 0.0% → pass 100.0%
- mistakes: fix-it makes hd check pass: n/a - → fail 55.1%
- mistakes: largest diagnostic text (bytes / 4): pass 35 tokens → fail 74 tokens
- mistakes: largest diagnostic JSON (bytes / 4): pass 59 tokens → fail 197 tokens
- answer-size: hd doc of a data type: fail - → pass 153 B
- answer-size: one failing hd test, text: pass 138 B → pass 319 B
- answer-size: one failing test, JSON object: fail - → pass 139 B
- answer-size: one diagnostic, JSON object: pass 233 B → pass 159 B
- recheck-precision: modules rechecked, private body edit: fail - → pass 1
- errors-per-run: semantic: 10 mistakes reported once: fail 0 of 10 → pass 10 of 10
- errors-per-run: mixed: 10 mistakes reported once: fail 0 of 10 → pass 10 of 10
- diag-location: diagnostics on the mistake's line: fail 0.0% → pass 98.6%
- fixit-safety: fix-its that add no error: n/a - → pass 100.0%
- fmt: hd fmt, 10k lines: pass 21 ms → pass 27 ms
- dev-speed: geomean dev / optimized: fail - → pass 1.44x
- dev-speed: worst case dev / optimized: fail - → pass 2.69x
- resources: warm check, 10k lines: CPU time: fail - → pass 0.0 ms
- resources: warm check, 10k lines: peak RSS: fail - → pass 17.6 MB
- resources: check, small, cold: fail - → pass 0.11 CPU-s, 58.1 MB
- resources: check, small, warm: fail - → pass 0.00 CPU-s, 17.2 MB
- resources: test, small, cold: fail - → pass 0.69 CPU-s, 128.9 MB
- resources: test, small, warm: fail - → pass 0.01 CPU-s, 37.6 MB
- resources: build, small, cold: fail - → pass 0.55 CPU-s, 112.9 MB
- resources: build, small, warm: fail - → pass 0.00 CPU-s, 17.7 MB
- resources: check, 10k, cold: fail - → pass 0.27 CPU-s, 92.3 MB
- resources: check, 10k, warm: fail - → pass 0.00 CPU-s, 17.6 MB
- resources: test, 10k, cold: fail - → pass 1.14 CPU-s, 170.6 MB
- resources: test, 10k, warm: fail - → pass 0.05 CPU-s, 57.8 MB
- resources: build, 10k, cold: fail - → pass 0.56 CPU-s, 115.1 MB
- resources: build, 10k, warm: fail - → pass 0.00 CPU-s, 17.5 MB
- resources: check, 50k, cold: fail - → pass 0.98 CPU-s, 242.2 MB
- resources: check, 50k, warm: fail - → pass 0.00 CPU-s, 25.3 MB
- resources: test, 50k, cold: fail - → pass 2.98 CPU-s, 400.3 MB
- resources: test, 50k, warm: fail - → pass 0.19 CPU-s, 117.3 MB
- resources: build, 50k, cold: fail - → pass 0.60 CPU-s, 124.9 MB
- resources: build, 50k, warm: fail - → pass 0.00 CPU-s, 25.6 MB
- startup: hd --version: wall time: pass 4.5 ms → pass 5.3 ms
- startup: hd check empty.hd, just written: wall time: fail - → pass 6.1 ms
- startup: hd check empty.hd, just written: CPU time: fail - → pass 0.0 ms
- startup: hd check empty.hd, settled: wall time: fail - → pass 6.1 ms
- startup: hd check empty.hd, settled: CPU time: fail - → pass 0.0 ms
- concurrency: p95 latency at N = 4 vs N = 1: fail - → pass 1.42x
- concurrency: p95 latency at N = 16 vs N = 1: fail - → pass 2.75x
- concurrency: total CPU growth exponent, N = 1 to 16: fail - → pass 0.58
- disk: artifacts per worktree: fail - → pass 0.0 MB
- cache-contention: dependency cache, 8 concurrent fetches: no corruption: fail - → pass intact
- cache-contention: compilation cache, 8 concurrent checks: no corruption: fail - → pass intact
- io-per-check: source files read, warm check after one edit: fail - → pass 1
- fetch-dedup: connections to the remote, 4 worktrees: fail - → pass 2
- proptest-perf: property cases per second: fail - → pass 108k/s
- proptest-perf: time to shrink a known failure: pass 0.3 ms → pass 4.4 ms
- unit-test-perf: 1,000 unit tests, warm: fail - → pass 50 ms
- unit-test-perf: overhead per unit test: fail - → pass 0.0 ms
- integration-test-perf: setup per integration test program: fail - → pass 6.0 ms
- integration-test-perf: total time growth in programs: fail - → pass 0.811
- integration-test-perf: cost per doc test: fail - → pass 4.4 ms
- runtime: geomean hd / Node: fail - → pass 0.44x
- runtime: fib: hd / Node: fail - → pass 0.77x
- runtime: sum: hd / Node: fail - → pass 0.13x
- runtime: string-build: hd / Node: fail - → pass 0.54x
- runtime: map: hd / Node: fail - → pass 0.73x
- runtime: sort: hd / Node: fail - → pass 0.44x
- allocations: counted loop, bytes per iteration: fail - → n/a -
- allocations: list loop, bytes per iteration: fail - → n/a -
- allocations: map loop, bytes per iteration: fail - → n/a -
- allocations: iterator chain, bytes per iteration: fail - → n/a -
- size-startup-heap: tiny program, release Wasm size: fail - → n/a -
- host-call-overhead: Fs read_text!, per call: fail - → pass 9.1 µs
- suspension-overhead: await of a ready value, per await: fail - → pass 3.9 ns
- suspension-overhead: all! of two ready tasks, throughput: fail - → pass 12.3M/s
- suspension-overhead: race! of two ready tasks, throughput: fail - → pass 9.2M/s
- text-throughput: string build, hd / Node MB/s: fail - → pass 2.40x
- text-throughput: split, hd / Node MB/s: fail - → pass 0.87x
- text-throughput: regex find_all, hd / Node MB/s: fail - → pass 0.52x
- long-run-memory: RSS growth after warm-up, 1 min: fail - → pass 0.0 MB
- conformance: listed known failures: fail 1 → pass 0
- incremental-soundness: incremental equals clean, after each edit: fail - → pass 100.0%

## Pillar 1

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| edit-latency | p50 check after an edit | 24 ms | ≤ 50 ms | PASS |  |
| edit-latency | p95 check after an edit | 25 ms | ≤ 200 ms | PASS |  |
| cold-check | median cold check, 10k lines | 274 ms | ≤ 1000 ms | PASS |  |
| test-latency | median edit-then-test | 105 ms | ≤ 300 ms | PASS |  |
| mistakes | programs with exactly one diagnostic | 100.0% | ≥ 95.0% | PASS | 69 of 69 |
| mistakes | one diagnostic with the expected code | 100.0% | ≥ 95.0% | PASS | 69 of 69 |
| mistakes | fix-it makes hd check pass | 55.1% | ≥ 80.0% | FAIL | 38 of 69 resolved; 38 offered a fix-it |
| mistakes | largest diagnostic text (bytes / 4) | 74 tokens | ≤ 60 tokens | FAIL | largest: interpolate-optional; median 35 tokens, 140 B; 63 of 69 within |
| mistakes | largest diagnostic JSON (bytes / 4) | 197 tokens | ≤ 60 tokens | FAIL | largest: interpolate-optional, 787 B; median 76 tokens, 304 B; 69 diagnostics |
| answer-size | hd doc of a data type | 153 B | ≤ 1000 B | PASS |  |
| answer-size | one failing hd test, text | 319 B | ≤ 800 B | PASS |  |
| answer-size | one failing test, JSON object | 139 B | ≤ 400 B | PASS |  |
| answer-size | one diagnostic, JSON object | 159 B | ≤ 600 B | PASS |  |
| determinism | inputs with byte-identical output | 8 of 8 | all identical | PASS |  |
| pathological | overlapping-from: time at 4x | 49 ms | ≤ 2000 ms | PASS |  |
| pathological | overlapping-from: peak RSS at 4x | 48.3 MB | ≤ 200.0 MB | PASS |  |
| pathological | overlapping-from: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 35 → 49 ms, start-up 22 ms |
| pathological | deep-blocks: time at 4x | 22 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-blocks: peak RSS at 4x | 39.8 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-blocks: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 23 → 22 ms, start-up 22 ms |
| pathological | deep-parens: time at 4x | 22 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-parens: peak RSS at 4x | 39.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-parens: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 21 → 22 ms, start-up 22 ms |
| pathological | method-chain: time at 4x | 28 ms | ≤ 2000 ms | PASS |  |
| pathological | method-chain: peak RSS at 4x | 40.3 MB | ≤ 200.0 MB | PASS |  |
| pathological | method-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 25 → 28 ms, start-up 22 ms |
| pathological | iterator-chain: time at 4x | 36 ms | ≤ 2000 ms | PASS |  |
| pathological | iterator-chain: peak RSS at 4x | 40.2 MB | ≤ 200.0 MB | PASS |  |
| pathological | iterator-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 29 → 36 ms, start-up 22 ms |
| pathological | wide-list-literal: time at 4x | 47 ms | ≤ 2000 ms | PASS |  |
| pathological | wide-list-literal: peak RSS at 4x | 46.0 MB | ≤ 200.0 MB | PASS |  |
| pathological | wide-list-literal: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 32 → 47 ms, start-up 22 ms |
| pathological | large-enum-match: time at 4x | 33 ms | ≤ 2000 ms | PASS |  |
| pathological | large-enum-match: peak RSS at 4x | 42.0 MB | ≤ 200.0 MB | PASS |  |
| pathological | large-enum-match: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 26 → 33 ms, start-up 22 ms |
| pathological | deep-generic: time at 4x | 26 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-generic: peak RSS at 4x | 40.0 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-generic: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 21 → 26 ms, start-up 22 ms |
| pathological | question-chain: time at 4x | 29 ms | ≤ 2000 ms | PASS |  |
| pathological | question-chain: peak RSS at 4x | 43.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | question-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 30 → 29 ms, start-up 22 ms |
| pathological | big-file: time at 4x | 115 ms | ≤ 2000 ms | PASS |  |
| pathological | big-file: peak RSS at 4x | 87.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | big-file: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 69 → 115 ms, start-up 22 ms |
| scale | fn-items check | 4.04x | ≤ 5x | PASS | hashes 195810 → 791110 (4.04x, limit 5.00x) |
| scale | fn-items fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | fn-items build | 4.02x | ≤ 5x | PASS | hashes 591018 → 2373905 (4.02x, limit 5.00x) |
| scale | bang-chain check | 4.04x | ≤ 5x | PASS | hashes 189442 → 765866 (4.04x, limit 5.00x) |
| scale | bang-chain fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | bang-chain build | 4.02x | ≤ 5x | PASS | hashes 542939 → 2183679 (4.02x, limit 5.00x) |
| scale | struct-items check | 4.06x | ≤ 5x | PASS | hashes 198222 → 804446 (4.06x, limit 5.00x) |
| scale | struct-items fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | struct-items build | 4.01x | ≤ 5x | PASS | hashes 762320 → 3057100 (4.01x, limit 5.00x) |
| scale | enum-items check | 4.00x | ≤ 5x | PASS | scope_probes 25500 → 102000 (4.00x, limit 5.00x) |
| scale | enum-items fmt | 4.00x | ≤ 5x | PASS | hashes 7576 → 30328 (4.00x, limit 5.00x) |
| scale | enum-items build | 4.00x | ≤ 5x | PASS | hashes 1658929 → 6638515 (4.00x, limit 5.00x) |
| scale | trait-items check | 4.01x | ≤ 5x | PASS | allocs 531199 → 2128935 (4.01x, limit 5.00x) |
| scale | trait-items fmt | 4.00x | ≤ 5x | PASS | hashes 7576 → 30328 (4.00x, limit 5.00x) |
| scale | trait-items build | 4.00x | ≤ 5x | PASS | allocs 1262680 → 5053566 (4.00x, limit 5.00x) |
| scale | impl-methods check | 4.05x | ≤ 5x | PASS | allocs 214531 → 869316 (4.05x, limit 5.00x) |
| scale | impl-methods fmt | 3.97x | ≤ 5x | PASS | allocs 4045 → 16057 (3.97x, limit 5.00x) |
| scale | impl-methods build | 4.01x | ≤ 5x | PASS | hashes 849129 → 3404400 (4.01x, limit 5.00x) |
| scale | traits-of-one-struct check | 4.01x | ≤ 5x | PASS | allocs 404094 → 1620219 (4.01x, limit 5.00x) |
| scale | traits-of-one-struct fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | traits-of-one-struct build | 4.00x | ≤ 5x | PASS | allocs 979902 → 3919692 (4.00x, limit 5.00x) |
| scale | impls-of-one-trait check | 4.02x | ≤ 5x | PASS | allocs 377992 → 1520891 (4.02x, limit 5.00x) |
| scale | impls-of-one-trait fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | impls-of-one-trait build | 4.00x | ≤ 5x | PASS | hashes 1770144 → 7087522 (4.00x, limit 5.00x) |
| scale | operator-impls check | 4.02x | ≤ 5x | PASS | allocs 465626 → 1870822 (4.02x, limit 5.00x) |
| scale | operator-impls fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | operator-impls build | 4.00x | ≤ 5x | PASS | scope_probes 25000 → 100000 (4.00x, limit 5.00x) |
| scale | derive-items check | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | derive-items fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | derive-items build | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | dyn-values check | 4.01x | ≤ 5x | PASS | allocs 461756 → 1853160 (4.01x, limit 5.00x) |
| scale | dyn-values fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | dyn-values build | 4.00x | ≤ 5x | PASS | scope_probes 15500 → 62000 (4.00x, limit 5.00x) |
| scale | consts check | 3.98x | ≤ 5x | PASS | hashes 63237 → 251705 (3.98x, limit 5.00x) |
| scale | consts fmt | 3.89x | ≤ 5x | PASS | allocs 2087 → 8109 (3.89x, limit 5.00x) |
| scale | consts build | 4.00x | ≤ 5x | PASS | loan_queries 4506 → 18006 (4.00x, limit 5.00x) |
| scale | local-items check | 4.00x | ≤ 5x | PASS | allocs 408101 → 1633160 (4.00x, limit 5.00x) |
| scale | local-items fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | local-items build | 4.00x | ≤ 5x | PASS | scope_probes 21500 → 86000 (4.00x, limit 5.00x) |
| scale | syntax-items check | 4.00x | ≤ 5x | PASS | item_body_checks 1700 → 6800 (4.00x, limit 5.00x) |
| scale | syntax-items fmt | 4.00x | ≤ 5x | PASS | hashes 17960 → 71864 (4.00x, limit 5.00x) |
| scale | syntax-items build | 4.00x | ≤ 5x | PASS | item_body_checks 1700 → 6800 (4.00x, limit 5.00x) |
| scale | struct-chain check | 4.05x | ≤ 5x | PASS | hashes 151162 → 612030 (4.05x, limit 5.00x) |
| scale | struct-chain fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | struct-chain-values check | 4.04x | ≤ 5x | PASS | hashes 115576 → 466960 (4.04x, limit 5.00x) |
| scale | struct-chain-values fmt | 4.02x | ≤ 5x | PASS | hashes 2082 → 8370 (4.02x, limit 5.00x) |
| scale | struct-chain-values build | 4.00x | ≤ 5x | PASS | scope_probes 4900 → 19600 (4.00x, limit 5.00x) |
| scale | modules check | 4.00x | ≤ 5x | PASS | hashes 1154357 → 4622549 (4.00x, limit 5.00x) |
| scale | modules fmt | 4.00x | ≤ 5x | PASS | hashes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | modules build | 4.00x | ≤ 5x | PASS | scope_probes 10500 → 42000 (4.00x, limit 5.00x) |
| scale | use-names check | 4.04x | ≤ 5x | PASS | hashes 215933 → 872925 (4.04x, limit 5.00x) |
| scale | use-names fmt | 4.01x | ≤ 5x | PASS | hashes 3783 → 15159 (4.01x, limit 5.00x) |
| scale | use-names build | 4.01x | ≤ 5x | PASS | hashes 613113 → 2457636 (4.01x, limit 5.00x) |
| scale | generic-fns check | 4.02x | ≤ 5x | PASS | hashes 304290 → 1223806 (4.02x, limit 5.00x) |
| scale | generic-fns fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | generic-fns build | 4.01x | ≤ 5x | PASS | hashes 1081084 → 4336941 (4.01x, limit 5.00x) |
| scale | generic-params check | 4.05x | ≤ 5x | PASS | hashes 16286 → 65894 (4.05x, limit 5.00x) |
| scale | generic-params fmt | 4.10x | ≤ 10x | PASS | alloc_bytes 350594 → 1438988 (4.10x, limit 10.00x) |
| scale | generic-params build | 4.04x | ≤ 5x | PASS | hashes 25576 → 103410 (4.04x, limit 5.00x) |
| scale | param-bounds check | 4.00x | ≤ 5x | PASS | hashes 56386 → 225710 (4.00x, limit 5.00x) |
| scale | param-bounds fmt | 4.04x | ≤ 5x | PASS | hashes 616 → 2488 (4.04x, limit 5.00x) |
| scale | param-bounds build | 4.01x | ≤ 5x | PASS | hashes 67722 → 271250 (4.01x, limit 5.00x) |
| scale | type-defaults check | 4.01x | ≤ 5x | PASS | allocs 694800 → 2783794 (4.01x, limit 5.00x) |
| scale | type-defaults fmt | 4.00x | ≤ 5x | PASS | hashes 7576 → 30328 (4.00x, limit 5.00x) |
| scale | type-defaults build | 4.00x | ≤ 5x | PASS | allocs 1514614 → 6059681 (4.00x, limit 5.00x) |
| scale | alias-chain check | 4.00x | ≤ 5x | PASS | scope_probes 6600 → 26400 (4.00x, limit 5.00x) |
| scale | alias-chain fmt | 4.03x | ≤ 5x | PASS | hashes 1234 → 4978 (4.03x, limit 5.00x) |
| scale | alias-chain build | 4.00x | ≤ 5x | PASS | scope_probes 6600 → 26400 (4.00x, limit 5.00x) |
| scale | row-chain check | 4.03x | ≤ 5x | PASS | hashes 222756 → 897708 (4.03x, limit 5.00x) |
| scale | row-chain fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | row-chain build | 4.02x | ≤ 5x | PASS | hashes 660765 → 2653957 (4.02x, limit 5.00x) |
| scale | row-traits check | 4.00x | ≤ 5x | PASS | scope_probes 2300 → 9200 (4.00x, limit 5.00x) |
| scale | row-traits fmt | 4.04x | ≤ 5x | PASS | hashes 616 → 2488 (4.04x, limit 5.00x) |
| scale | row-traits build | 4.00x | ≤ 5x | PASS | scope_probes 2300 → 9200 (4.00x, limit 5.00x) |
| scale | closures check | 4.00x | ≤ 5x | PASS | scope_probes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | closures fmt | 3.94x | ≤ 5x | PASS | allocs 3061 → 12073 (3.94x, limit 5.00x) |
| scale | closures build | 4.00x | ≤ 5x | PASS | scope_probes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | generic-local-fns check | 4.03x | ≤ 5x | PASS | hashes 244192 → 984584 (4.03x, limit 5.00x) |
| scale | generic-local-fns fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | generic-local-fns build | 4.01x | ≤ 5x | PASS | hashes 1210750 → 4852330 (4.01x, limit 5.00x) |
| scale | let-statements check | 4.00x | ≤ 5x | PASS | scope_probes 500 → 2000 (4.00x, limit 5.00x) |
| scale | let-statements fmt | 3.94x | ≤ 5x | PASS | allocs 2554 → 10066 (3.94x, limit 5.00x) |
| scale | let-statements build | 4.08x | ≤ 5x | PASS | hashes 289396 → 1181937 (4.08x, limit 5.00x) |
| scale | matches check | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | matches fmt | 3.97x | ≤ 5x | PASS | allocs 6057 → 24069 (3.97x, limit 5.00x) |
| scale | matches build | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | enum-arms check | 4.00x | ≤ 5x | PASS | scope_probes 5000 → 20000 (4.00x, limit 5.00x) |
| scale | enum-arms fmt | 3.91x | ≤ 5x | PASS | allocs 1551 → 6065 (3.91x, limit 5.00x) |
| scale | enum-arms build | 4.00x | ≤ 5x | PASS | scope_probes 5000 → 20000 (4.00x, limit 5.00x) |
| scale | tuple-patterns check | 4.02x | ≤ 5x | PASS | hashes 91329 → 367009 (4.02x, limit 5.00x) |
| scale | tuple-patterns fmt | 3.95x | ≤ 5x | PASS | allocs 3054 → 12066 (3.95x, limit 5.00x) |
| scale | tuple-patterns build | 4.01x | ≤ 5x | PASS | hashes 467469 → 1873816 (4.01x, limit 5.00x) |
| scale | range-patterns check | 4.03x | ≤ 5x | PASS | hashes 255555 → 1029187 (4.03x, limit 5.00x) |
| scale | range-patterns fmt | 4.01x | ≤ 5x | PASS | hashes 3784 → 15160 (4.01x, limit 5.00x) |
| scale | range-patterns build | 4.01x | ≤ 5x | PASS | hashes 1008871 → 4044442 (4.01x, limit 5.00x) |
| scale | wide-struct check | 4.00x | ≤ 5x | PASS | allocs 34423 → 137781 (4.00x, limit 5.00x) |
| scale | wide-struct fmt | 3.95x | ≤ 5x | PASS | allocs 2544 → 10056 (3.95x, limit 5.00x) |
| scale | wide-struct build | 4.00x | ≤ 5x | PASS | scope_probes 4500 → 18000 (4.00x, limit 5.00x) |
| scale | call-args check | 4.00x | ≤ 5x | PASS | scope_probes 1100 → 4400 (4.00x, limit 5.00x) |
| scale | call-args fmt | 4.10x | ≤ 10x | PASS | alloc_bytes 361569 → 1482933 (4.10x, limit 10.00x) |
| scale | call-args build | 4.00x | ≤ 5x | PASS | scope_probes 1100 → 4400 (4.00x, limit 5.00x) |
| scale | binary-chain check | 4.00x | ≤ 5x | PASS | hashes 2500 → 10000 (4.00x, limit 5.00x) |
| scale | binary-chain fmt | 3.78x | ≤ 5x | PASS | allocs 545 → 2060 (3.78x, limit 5.00x) |
| scale | binary-chain build | 4.04x | ≤ 5x | PASS | hashes 36420 → 147021 (4.04x, limit 5.00x) |
| scale | interpolation check | 4.00x | ≤ 5x | PASS | trait_lookup 2501 → 10001 (4.00x, limit 5.00x) |
| scale | interpolation fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | interpolation build | 4.03x | ≤ 5x | PASS | hashes 4582960 → 18484357 (4.03x, limit 5.00x) |
| scale | list-literal check | 4.00x | ≤ 5x | PASS | hashes 7392 → 29580 (4.00x, limit 5.00x) |
| scale | list-literal fmt | 3.82x | ≤ 5x | PASS | allocs 533 → 2038 (3.82x, limit 5.00x) |
| scale | list-literal build | 4.11x | ≤ 5x | PASS | hashes 60401 → 248397 (4.11x, limit 5.00x) |
| scale | method-chain check | 4.00x | ≤ 5x | PASS | trait_lookup 500 → 2000 (4.00x, limit 5.00x) |
| scale | method-chain fmt | 4.04x | ≤ 10x | PASS | alloc_bytes 838129 → 3386711 (4.04x, limit 10.00x) |
| scale | method-chain build | 4.00x | ≤ 5x | PASS | trait_lookup 500 → 2000 (4.00x, limit 5.00x) |
| scale | pipe-chain check | 4.00x | ≤ 5x | PASS | scope_probes 500 → 2000 (4.00x, limit 5.00x) |
| scale | pipe-chain fmt | 3.77x | ≤ 5x | PASS | allocs 546 → 2056 (3.77x, limit 5.00x) |
| scale | pipe-chain build | 4.00x | ≤ 5x | PASS | scope_probes 500 → 2000 (4.00x, limit 5.00x) |
| scale | question-chain check | 4.00x | ≤ 5x | PASS | scope_probes 500 → 2000 (4.00x, limit 5.00x) |
| scale | question-chain fmt | 3.94x | ≤ 5x | PASS | allocs 1533 → 6044 (3.94x, limit 5.00x) |
| scale | question-chain build | 4.00x | ≤ 5x | PASS | scope_probes 500 → 2000 (4.00x, limit 5.00x) |
| scale | if-nest check | 3.91x | ≤ 15.11x | PASS | hashes 774 → 3030 (3.91x, limit 15.11x) |
| scale | if-nest fmt | - | ≤ 15.11x | PASS | no counter reached the floor |
| scale | if-nest build | 4.08x | ≤ 15.11x | PASS | hashes 6588 → 26887 (4.08x, limit 15.11x) |
| scale | block-nest check | 3.94x | ≤ 15.29x | PASS | hashes 832 → 3280 (3.94x, limit 15.29x) |
| scale | block-nest fmt | - | ≤ 15.29x | PASS | no counter reached the floor |
| scale | block-nest build | 4.04x | ≤ 15.29x | PASS | hashes 7118 → 28788 (4.04x, limit 15.29x) |
| scale | for-nest check | 5.62x | ≤ 14.5x | PASS | hashes 3674 → 20666 (5.62x, limit 14.50x) |
| scale | for-nest fmt | - | ≤ 14.5x | PASS | no counter reached the floor |
| scale | for-nest build | 4.11x | ≤ 14.5x | PASS | hashes 32372 → 133157 (4.11x, limit 14.50x) |
| scale | while-nest check | 3.87x | ≤ 15.11x | PASS | hashes 1053 → 4077 (3.87x, limit 15.11x) |
| scale | while-nest fmt | - | ≤ 15.11x | PASS | no counter reached the floor |
| scale | while-nest build | 4.00x | ≤ 15.11x | PASS | control 400 → 1600 (4.00x, limit 15.11x) |
| scale | match-nest check | 4.61x | ≤ 16.03x | PASS | hashes 1984 → 9148 (4.61x, limit 16.03x) |
| scale | match-nest fmt | - | ≤ 16.03x | PASS | no counter reached the floor |
| scale | match-nest build | 4.19x | ≤ 16.03x | PASS | hashes 8174 → 34283 (4.19x, limit 16.03x) |
| scale | closure-nest check | 3.95x | ≤ 11.45x | PASS | hashes 2827 → 11162 (3.95x, limit 11.45x) |
| scale | closure-nest fmt | - | ≤ 11.45x | PASS | no counter reached the floor |
| scale | closure-nest build | 7.47x | ≤ 11.45x | PASS | hashes 16048 → 119943 (7.47x, limit 11.45x) |
| scale | option-nest check | 4.18x | ≤ 5x | PASS | hashes 1864 → 7792 (4.18x, limit 5.00x) |
| scale | option-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | option-nest build | 4.09x | ≤ 5x | PASS | hashes 13455 → 55019 (4.09x, limit 5.00x) |
| scale | list-type-nest check | 4.27x | ≤ 5x | PASS | hashes 1301 → 5556 (4.27x, limit 5.00x) |
| scale | list-type-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | list-type-nest build | 3.97x | ≤ 5x | PASS | hashes 6221 → 24683 (3.97x, limit 5.00x) |
| scale | generic-nest check | 4.32x | ≤ 5x | PASS | hashes 1638 → 7070 (4.32x, limit 5.00x) |
| scale | generic-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-nest build | 4.89x | ≤ 5x | PASS | hashes 7529 → 36853 (4.89x, limit 5.00x) |
| scale | paren-nest check | 3.70x | ≤ 5x | PASS | allocs 364 → 1348 (3.70x, limit 5.00x) |
| scale | paren-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | paren-nest build | 3.81x | ≤ 5x | PASS | allocs 915 → 3490 (3.81x, limit 5.00x) |
| scale | arith-nest check | 4.00x | ≤ 5x | PASS | hashes 440 → 1760 (4.00x, limit 5.00x) |
| scale | arith-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | arith-nest build | 4.17x | ≤ 5x | PASS | hashes 7570 → 31563 (4.17x, limit 5.00x) |
| scale | bool-nest check | 3.95x | ≤ 5x | PASS | hashes 391 → 1543 (3.95x, limit 5.00x) |
| scale | bool-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | bool-nest build | 4.09x | ≤ 5x | PASS | use_facts 855 → 3495 (4.09x, limit 5.00x) |
| scale | bit-nest check | 3.99x | ≤ 5x | PASS | hashes 820 → 3268 (3.99x, limit 5.00x) |
| scale | bit-nest fmt | 5.84x | ≤ 10x | PASS | alloc_bytes 206985 → 1209058 (5.84x, limit 10.00x) |
| scale | bit-nest build | 4.24x | ≤ 5x | PASS | hashes 11197 → 47461 (4.24x, limit 5.00x) |
| scale | tuple-nest check | 4.09x | ≤ 5x | PASS | hashes 2058 → 8426 (4.09x, limit 5.00x) |
| scale | tuple-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | tuple-nest build | 4.02x | ≤ 5x | PASS | hashes 13263 → 53379 (4.02x, limit 5.00x) |
| scale | tuple-nest-string check | 4.06x | ≤ 5x | PASS | hashes 2079 → 8447 (4.06x, limit 5.00x) |
| scale | tuple-nest-string fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | tuple-nest-string build | 4.31x | ≤ 5x | PASS | control 406 → 1750 (4.31x, limit 5.00x) |
| scale | if-expr-nest check | 3.74x | ≤ 5x | PASS | hashes 324 → 1212 (3.74x, limit 5.00x) |
| scale | if-expr-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | if-expr-nest build | 3.83x | ≤ 5x | PASS | use_facts 628 → 2404 (3.83x, limit 5.00x) |
| scale | call-nest check | 3.86x | ≤ 5x | PASS | hashes 571 → 2203 (3.86x, limit 5.00x) |
| scale | call-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | call-nest build | 2.89x | ≤ 5x | PASS | hashes 5316 → 15363 (2.89x, limit 5.00x) |
| scale | index-nest check | - | ≤ 5x | PASS | no counter reached the floor |
| scale | index-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | index-nest build | 4.07x | ≤ 5x | PASS | hashes 3292 → 13382 (4.07x, limit 5.00x) |
| scale | fn-nest check | 3.96x | ≤ 13.42x | PASS | hashes 3012 → 11928 (3.96x, limit 13.42x) |
| scale | fn-nest fmt | - | ≤ 13.42x | PASS | no counter reached the floor |
| scale | fn-nest build | 4.00x | ≤ 13.42x | PASS | use_facts 1536 → 6144 (4.00x, limit 13.42x) |
| scale | module-path-nest check | 5.09x | ≤ 14.36x | PASS | hashes 35172 → 178996 (5.09x, limit 14.36x) |
| scale | module-path-nest fmt | 9.99x | ≤ 28.72x | PASS | alloc_bytes 158233 → 1580610 (9.99x, limit 28.72x) |
| scale | module-path-nest build | 7.49x | ≤ 14.36x | PASS | hashes 1875 → 14043 (7.49x, limit 14.36x) |
| scale | coverage: node kinds | 122/122 | 122/122 | PASS | exempt: Error |
| scale | coverage: node kinds repeated | 113/122 | reported | PASS | in no repeat shape: ReturnStmt, RangeExpr, LogicalOrExpr, LogicalAndExpr, BitwiseOrExpr, BitwiseXorExpr, BitwiseAndExpr, ShiftExpr, WhileExpr; exempt: Error |
| scale | coverage: node kinds nested | 59/122 | reported | PASS | in no nest shape: EnumDecl, TraitDecl, ImplDecl, TypeDecl, TestsBlock, Decorator, DefaultValue, ConstParameter, LifetimeParameter, BoundList, WhereClause, WhereBound, TypeDefault, ConstArgument, AssociatedTypeBinding, NamedArgument, EmbeddedField, EnumVariant, VariantSharedData, AssociatedTypeDecl, Derivation, DiscardStmt, BreakStmt, ContinueStmt, UsingStmt, ElseIfClause, MatchGuard, PipeExpr, RefExpr, DerefExpr, PowerExpr, TryExpr, SuspendExpr, PathExpr, TypeArgsExpr, TrailingCallExpr, PlaceholderExpr, MapExpr, MapEntry, SpreadExpr, ComprehensionExpr, ComprehensionFor, ComprehensionIf, ContextExpr, ContextEntry, Interpolation, LiteralPattern, NamedPattern, DataPattern, DataPatternField, SpreadPattern, RangePattern, DynType, ImplType, RefType, UnionType, ParenType, FunctionType, ProjectionType, ContextType, RestType, InferType, MarkerBound; exempt: Error |
| recheck-precision | modules rechecked, private body edit | 1 | ≤ 1 | PASS |  |
| recheck-precision | modules rechecked, public signature edit | 4 | ≤ 3 | FAIL | m004 and its dependents |
| errors-per-run | semantic: 10 mistakes reported once | 10 of 10 | all, once | PASS | 0 reported twice or more; 0 on other lines |
| errors-per-run | mixed: 10 mistakes reported once | 10 of 10 | all, once | PASS | 0 reported twice or more; 0 on other lines |
| diag-location | diagnostics on the mistake's line | 98.6% | ≥ 95.0% | PASS | 68 of 69; misses: operator-line-break@9 |
| fixit-safety | fix-its that add no error | 100.0% | ≥ 100.0% | PASS | 38 of 38 safe |
| fmt | hd fmt, 10k lines | 27 ms | ≤ 200 ms | PASS |  |
| fmt | second hd fmt changes nothing | no change | idempotent | PASS |  |
| check-cost | checked run time / unchecked run time | 2.00x | ≤ 1.30x | FAIL | checked 332 ms, unchecked 166 ms |
| dev-speed | geomean dev / optimized | 1.44x | ≤ 4.00x | PASS | fib 0.96x, sum 1.05x, string-build 1.95x, map 1.17x, sort 2.69x |
| dev-speed | worst case dev / optimized | 2.69x | ≤ 10.00x | PASS | sort |

## Pillar 2

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| resources | warm check, 10k lines: CPU time | 0.0 ms | ≤ 200 ms | PASS |  |
| resources | warm check, 10k lines: peak RSS | 17.6 MB | ≤ 50.0 MB | PASS |  |
| resources | check, small, cold | 0.11 CPU-s, 58.1 MB | completes ≤ 30 s | PASS | wall 124 ms |
| resources | check, small, warm | 0.00 CPU-s, 17.2 MB | completes ≤ 30 s | PASS | wall 6.7 ms |
| resources | test, small, cold | 0.69 CPU-s, 128.9 MB | completes ≤ 30 s | PASS | wall 705 ms |
| resources | test, small, warm | 0.01 CPU-s, 37.6 MB | completes ≤ 30 s | PASS | wall 26 ms |
| resources | build, small, cold | 0.55 CPU-s, 112.9 MB | completes ≤ 30 s | PASS | wall 564 ms |
| resources | build, small, warm | 0.00 CPU-s, 17.7 MB | completes ≤ 30 s | PASS | wall 6.5 ms |
| resources | check, 10k, cold | 0.27 CPU-s, 92.3 MB | completes ≤ 30 s | PASS | wall 277 ms |
| resources | check, 10k, warm | 0.00 CPU-s, 17.6 MB | completes ≤ 30 s | PASS | wall 8.2 ms |
| resources | test, 10k, cold | 1.14 CPU-s, 170.6 MB | completes ≤ 30 s | PASS | wall 1154 ms |
| resources | test, 10k, warm | 0.05 CPU-s, 57.8 MB | completes ≤ 30 s | PASS | wall 64 ms |
| resources | build, 10k, cold | 0.56 CPU-s, 115.1 MB | completes ≤ 30 s | PASS | wall 576 ms |
| resources | build, 10k, warm | 0.00 CPU-s, 17.5 MB | completes ≤ 30 s | PASS | wall 8.5 ms |
| resources | check, 50k, cold | 0.98 CPU-s, 242.2 MB | completes ≤ 150 s | PASS | wall 992 ms |
| resources | check, 50k, warm | 0.00 CPU-s, 25.3 MB | completes ≤ 150 s | PASS | wall 13 ms |
| resources | test, 50k, cold | 2.98 CPU-s, 400.3 MB | completes ≤ 150 s | PASS | wall 2993 ms |
| resources | test, 50k, warm | 0.19 CPU-s, 117.3 MB | completes ≤ 150 s | PASS | wall 215 ms |
| resources | build, 50k, cold | 0.60 CPU-s, 124.9 MB | completes ≤ 150 s | PASS | wall 615 ms |
| resources | build, 50k, warm | 0.00 CPU-s, 25.6 MB | completes ≤ 150 s | PASS | wall 13 ms |
| long-session | RSS growth, REPL inputs 100 to 1000 | 713.0 MB | ≤ 22.0 MB | FAIL | RSS 96.8 MB at input 100, 809.8 MB at input 1000; build per input 106 ms at 50, 1118 ms at 1000; 4 KiB pages |
| startup | hd --version: wall time | 5.3 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: peak RSS | 9.8 MB | ≤ 10.0 MB | PASS |  |
| startup | hd check empty.hd, just written: wall time | 6.1 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: peak RSS | 17.0 MB | ≤ 10.0 MB | FAIL |  |
| startup | hd check empty.hd, settled: wall time | 6.1 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: peak RSS | 16.8 MB | ≤ 10.0 MB | FAIL |  |
| concurrency | p95 latency at N = 4 vs N = 1 | 1.42x | ≤ 1.50x | PASS | p95 113 ms at N = 1; 4 cores; total CPU 290 ms |
| concurrency | p95 latency at N = 16 vs N = 1 | 2.75x | ≤ 6.00x | PASS | p95 113 ms at N = 1; 4 cores; total CPU 690 ms |
| concurrency | total CPU growth exponent, N = 1 to 16 | 0.58 | &lt; 1.00 (sublinear) | PASS | 140 ms at N = 1, 690 ms at N = 16 |
| disk | artifacts per worktree | 0.0 MB | ≤ 10.0 MB | PASS | 10 files; HD_CACHE 14.3 MB, shared per user, not counted |
| disk | toolchain, once per machine | 35.3 MB | recorded, no target | PASS | toolchain files: /home/runner/work/hd-lang/hd-lang/target/dist/hd |
| parallel-speedup | speedup, 50k lines, 4 threads vs 1 | 1.88x | ≥ 2.40x | FAIL | by --jobs |
| cache-contention | dependency cache, 8 concurrent fetches: no corruption | intact | no corruption | PASS |  |
| cache-contention | dependency cache, 8 concurrent fetches: fetched once | 16 | ≤ 2, one check's connections | FAIL | connections to the remote |
| cache-contention | compilation cache, 8 concurrent checks: no corruption | intact | no corruption | PASS |  |
| cache-contention | compilation cache, 8 concurrent checks: written once | 311 files | the files of one check's cache | FAIL | one check alone: 36 files |
| cache-growth | cache size after 100 edits, cap 5 MB | 13.6 MB | ≤ 5.0 MB | FAIL | cap set by HD_CACHE_MAX_SIZE |
| io-per-check | source files read, warm check after one edit | 1 | ≤ 1 | PASS | 80 stat'ed; 79 source files; edited src/m039.hd |
| fetch-dedup | connections to the remote, 4 worktrees | 2 | = the first worktree's | PASS | the first worktree's: 2 |

## Pillar 3

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| proptest-perf | property cases per second | 108k/s | ≥ 100k/s | PASS | 6000 extra cases took 55 ms; hd test, median of 3 |
| proptest-perf | time to shrink a known failure | 4.4 ms | ≤ 1000 ms | PASS | shrink=500 minus shrink=0, median of 3 |
| unit-test-perf | 1,000 unit tests, warm | 50 ms | ≤ 1000 ms | PASS | the run reports 1000 of 1000 passed |
| unit-test-perf | overhead per unit test | 0.0 ms | ≤ 1.0 ms | PASS | 100 tests: 19 ms |
| integration-test-perf | setup per integration test program | 6.0 ms | ≤ 20 ms | PASS | 10 programs: 78 ms for 21 tests, 3.7 ms per test |
| integration-test-perf | total time growth in programs | 0.811 | exponent &lt; 1 (sublinear) | PASS | beyond the 0-program run: 18 ms at 2, 67 ms at 10 programs |
| integration-test-perf | cost per doc test | 4.4 ms | ≤ 20 ms | PASS | 10 doc tests: 56 ms; the run reports 11 of 11 passed |
| runtime | geomean hd / Node | 0.44x | ≤ 1.50x | PASS | 5 cases |
| runtime | fib: hd / Node | 0.77x | ≤ 3.00x | PASS | hd 6.2 ms (p10 6.1, p90 6.2), Node 8.1 ms, Python 77 ms; release build, run as hd run |
| runtime | sum: hd / Node | 0.13x | ≤ 3.00x | PASS | hd 5.4 ms (p10 5.4, p90 5.5), Node 43 ms, Python 252 ms; release build, run as hd run |
| runtime | string-build: hd / Node | 0.54x | ≤ 3.00x | PASS | hd 2.7 ms (p10 2.7, p90 2.8), Node 5.1 ms, Python 11 ms; release build, run as hd run |
| runtime | map: hd / Node | 0.73x | ≤ 3.00x | PASS | hd 4.3 ms (p10 4.2, p90 4.3), Node 5.8 ms, Python 15 ms; release build, run as hd run |
| runtime | sort: hd / Node | 0.44x | ≤ 3.00x | PASS | hd 8.1 ms (p10 8.0, p90 8.3), Node 19 ms, Python 15 ms; release build, run as hd run |
| allocations | counted loop, bytes per iteration | - | 0 allocations (&lt; 1 B/iter) | N/A | not supported by this hd: the program does not run on Node, so V8 heap statistics are out of reach, and no other allocation counter is known |
| allocations | list loop, bytes per iteration | - | 0 allocations (&lt; 1 B/iter) | N/A | not supported by this hd: the program does not run on Node, so V8 heap statistics are out of reach, and no other allocation counter is known |
| allocations | map loop, bytes per iteration | - | 0 allocations (&lt; 1 B/iter) | N/A | not supported by this hd: the program does not run on Node, so V8 heap statistics are out of reach, and no other allocation counter is known |
| allocations | iterator chain, bytes per iteration | - | ≤ 1 allocation (≤ 32 B/iter) | N/A | not supported by this hd: the program does not run on Node, so V8 heap statistics are out of reach, and no other allocation counter is known |
| size-startup-heap | tiny program, release Wasm size | - | ≤ 2048 B | N/A | not supported by this hd: the build wrote no .wasm file (release build, run as hd run) |
| size-startup-heap | tiny program, start to first output | 6.1 ms | ≤ 5.0 ms | FAIL | release build, run as hd run |
| size-startup-heap | peak heap, map: hd / Node | 0.70x | ≤ 2.00x | PASS | hd +9.8 MB, Node +13.9 MB over an empty program |
| size-startup-heap | peak heap, string-build: hd / Node | 0.22x | ≤ 2.00x | PASS | hd +4.3 MB, Node +19.6 MB over an empty program |
| host-call-overhead | Console println, per call | 2.5 µs | ≤ 1.0 µs | FAIL | 100000 calls; release build, run as hd run |
| host-call-overhead | Fs read_text!, per call | 9.1 µs | ≤ 10 µs | PASS | 10000 calls; release build, run as hd run |
| host-call-overhead | serde boundary (list_dir!), per call | 16 µs | ≤ 5.0 µs | FAIL | 10000 calls; release build, run as hd run |
| suspension-overhead | await of a ready value, per await | 3.9 ns | ≤ 100 ns | PASS | 3.9 ns per iteration; release build, run as hd run |
| suspension-overhead | all! of two ready tasks, throughput | 12.3M/s | ≥ 1.0M/s | PASS | 162 ns per iteration; release build, run as hd run |
| suspension-overhead | race! of two ready tasks, throughput | 9.2M/s | ≥ 1.0M/s | PASS | 218 ns per iteration; release build, run as hd run |
| serde-throughput | JSON encode, hd / Node MB/s | 0.13x | ≥ 0.50x | FAIL | hd 77 MB/s (45488 B document), Node 611 MB/s; release build, run as hd run |
| serde-throughput | JSON decode, hd / Node MB/s | 0.18x | ≥ 0.50x | FAIL | hd 42 MB/s (45488 B document), Node 231 MB/s; release build, run as hd run |
| text-throughput | string build, hd / Node MB/s | 2.40x | ≥ 0.50x | PASS | hd 386 MB/s, Node 161 MB/s; 100000 words, 1088890 bytes per text; hd StringBuilder, Node Array.join; release build, run as hd run |
| text-throughput | split, hd / Node MB/s | 0.87x | ≥ 0.50x | PASS | hd 421 MB/s, Node 483 MB/s; 100000 words, 1088890 bytes per text; release build, run as hd run |
| text-throughput | regex find_all, hd / Node MB/s | 0.52x | ≥ 0.50x | PASS | hd 59 MB/s, Node 113 MB/s; 100000 words, 1088890 bytes per text; release build, run as hd run |
| dead-code | Wasm bytes per 1,000 lines | - | ≤ 10240 B | FAIL | the build wrote no file to measure (release build, run as hd run) |
| dead-code | no unused std in the program | - | none | FAIL | the build wrote no file to measure (release build, run as hd run) |
| long-run-memory | RSS growth after warm-up, 1 min | 0.0 MB | ≤ 10.0 MB | PASS | 17632000 requests; RSS 36.3 MB after warm-up, 36.3 MB at the end; release build, run as hd run |

## Correctness gate

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| conformance | pass rate, known failures excluded | 100.0% | ≥ 100.0% | PASS | 9856 of 9856 unlisted cases passed |
| conformance | listed known failures | 0 | ≤ 0 | PASS | KNOWN_FAILURES.tsv |
| incremental-soundness | incremental equals clean, after each edit | 100.0% | ≥ 100.0% | PASS | 20 of 20 runs matched over 16 edits |

## Recent runs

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
- [2026-11-20T20](daily/2026-11-20T20.json)
- [2026-11-20T05](daily/2026-11-20T05.json)
- [2026-11-19T20](daily/2026-11-19T20.json)
- [2026-11-19T05](daily/2026-11-19T05.json)
