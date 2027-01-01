# Daily goal metrics

Finished: 2027-01-01T19:48:55.631Z. Commit: e7eb0bdc166eae8e17844e8a5c627db90a31f788.
Machine: ubuntu-latest, 4 CPUs (AMD EPYC 9V45 96-Core Processor).
Compiler: target/dist/hd.

507 passed, 15 failed, 21 n/a.

Timing movements of 10% or less are flagged as noise, not regressions.

## Changed since the previous run

- edit-latency: p50 check after a body edit: pass 31 ms → pass 27 ms
- edit-latency: p50 check after a signature edit: pass 36 ms → pass 30 ms
- edit-latency: p95 check after a signature edit: pass 50 ms → pass 32 ms
- cold-check: median cold check, 10k lines: pass 222 ms → pass 173 ms
- build-latency: num-hd dev cold: pass 1875 ms → pass 1372 ms
- build-latency: num-hd dev warm: pass 12 ms → pass 10 ms
- build-latency: num-hd dev edit: pass 195 ms → pass 171 ms
- test-latency: median edit-then-test: pass 103 ms → pass 71 ms
- pathological: overlapping-from: time at 4x: pass 53 ms → pass 38 ms
- pathological: deep-blocks: time at 4x: pass 20 ms → pass 17 ms
- pathological: deep-blocks: peak RSS at 4x: pass 62.2 MB → pass 53.5 MB
- pathological: deep-parens: time at 4x: pass 22 ms → pass 16 ms
- pathological: deep-parens: peak RSS at 4x: pass 61.8 MB → pass 53.4 MB
- pathological: method-chain: time at 4x: pass 26 ms → pass 19 ms
- pathological: iterator-chain: time at 4x: pass 33 ms → pass 26 ms
- pathological: iterator-chain: peak RSS at 4x: pass 65.4 MB → pass 56.3 MB
- pathological: wide-list-literal: time at 4x: pass 58 ms → pass 42 ms
- pathological: wide-list-literal: peak RSS at 4x: pass 89.3 MB → pass 79.8 MB
- pathological: large-enum-match: time at 4x: pass 27 ms → pass 23 ms
- pathological: large-enum-match: peak RSS at 4x: pass 72.5 MB → pass 56.6 MB
- pathological: deep-generic: time at 4x: pass 21 ms → pass 17 ms
- pathological: deep-generic: peak RSS at 4x: pass 62.3 MB → pass 53.7 MB
- pathological: question-chain: time at 4x: pass 27 ms → pass 21 ms
- pathological: question-chain: peak RSS at 4x: pass 64.5 MB → pass 55.4 MB
- pathological: big-file: time at 4x: pass 152 ms → pass 106 ms
- pathological: big-file: growth exponent: pass 0.92 → n/a noise
- scale: paren-nest build: pass 4.65x → pass 4.03x
- fmt: hd fmt, 10k lines: pass 23 ms → pass 19 ms
- check-cost: checked run time / unchecked run time: fail 2.39x → fail 1.93x
- startup: hd --version: wall time: pass 3.0 ms → pass 1.0 ms
- startup: hd --version: CPU time: pass 1.0 ms → pass 0.5 ms
- startup: hd --version: peak RSS: pass 7.2 MB → pass 5.2 MB
- startup: hd check empty.hd, just written: wall time: pass 5.0 ms → pass 6.0 ms
- startup: hd check empty.hd, just written: CPU time: pass 4.5 ms → pass 4.0 ms
- startup: hd check empty.hd, just written: peak RSS: fail 29.5 MB → fail 22.0 MB
- startup: hd check empty.hd, settled: wall time: pass 6.0 ms → pass 5.0 ms
- startup: hd check empty.hd, settled: CPU time: pass 5.0 ms → pass 4.0 ms
- startup: hd check empty.hd, settled: peak RSS: fail 29.2 MB → fail 21.9 MB
- concurrency: same edits, p95 latency at N = 16 vs N = 1: pass 4.59x → pass 5.21x
- concurrency: distinct edits, p95 latency at N = 16 vs N = 1: fail 6.15x → fail 7.04x
- disk: artifacts per worktree: pass 15170 B → pass 10591 B
- disk: toolchain, once per machine: pass 49.5 MB → pass 42.2 MB
- proptest-perf: property cases per second: pass 286k/s → pass 316k/s
- proptest-perf: time to shrink a known failure: pass 3.0 ms → pass 7.0 ms
- unit-test-perf: 1,000 unit tests, warm: pass 93 ms → pass 120 ms
- unit-test-perf: overhead per unit test: pass 86 µs → pass 111 µs
- integration-test-perf: setup per integration test program: pass 0.3 ms → pass 0.6 ms
- size-startup-heap: tiny program, start to first output: pass 3.0 ms → pass 1.0 ms
- size-startup-heap: peak RSS above baseline, map: hd / Node: n/a noise → pass 0.61x
- size-startup-heap: peak RSS above baseline, string-build: hd / Node: n/a noise → pass 0.19x
- host-call-overhead: Console println, per call: fail 1.4 µs → fail 1.8 µs
- host-call-overhead: Fs read_text!, per call: pass 3.2 µs → pass 6.8 µs
- host-call-overhead: serde boundary (list_dir!), per call: fail 7.2 µs → fail 14 µs
- suspension-overhead: all! of two ready tasks, throughput: pass 44.4M/s → pass 50.0M/s
- suspension-overhead: race! of two ready tasks, throughput: pass 30.8M/s → pass 40.0M/s
- serde-throughput: JSON encode, hd / Node MB/s: pass 0.57x → pass 0.71x
- serde-throughput: JSON decode, hd / Node MB/s: pass 0.88x → pass 1.00x
- text-throughput: string build, hd / Node MB/s: pass 9.26x → pass 7.17x
- text-throughput: split, hd / Node MB/s: pass 3.97x → pass 3.49x

## Pillar 1

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| edit-latency | p50 check after a body edit | 27 ms | ≤ 50 ms | PASS | body edits in order (ms): 32, 72, 28, 28, 24, 26, 27, 28, 26, 26, 26, 29, 25, 26, 28, 30, 28, 24, 29, 26 |
| edit-latency | p95 check after a body edit | 32 ms | ≤ 200 ms | PASS | body edits in order (ms): 32, 72, 28, 28, 24, 26, 27, 28, 26, 26, 26, 29, 25, 26, 28, 30, 28, 24, 29, 26 Timing change ≤10%: noise. |
| edit-latency | p50 check after a signature edit | 30 ms | ≤ 50 ms | PASS | signature edits in order (ms): 30, 29, 30, 33, 30, 28, 31, 32, 32, 31, 32, 26, 29, 31, 30, 32, 29, 30, 28, 32 |
| edit-latency | p95 check after a signature edit | 32 ms | ≤ 200 ms | PASS | signature edits in order (ms): 30, 29, 30, 33, 30, 28, 31, 32, 32, 31, 32, 26, 29, 31, 30, 32, 29, 30, 28, 32 |
| cold-check | median cold check, 10k lines | 173 ms | ≤ 1000 ms | PASS |  |
| build-latency | num-hd dev cold | 1372 ms | successful completion | PASS | bench executable, two workers, wall time |
| build-latency | num-hd dev warm | 10 ms | successful completion | PASS | bench executable, two workers, wall time |
| build-latency | num-hd dev edit | 171 ms | successful completion | PASS | bench executable, two workers, wall time |
| test-latency | median edit-then-test | 71 ms | ≤ 300 ms | PASS |  |
| test-latency | num-hd dev cold | - | successful completion | FAIL | num-hd dev cold exited 101: error: fft/tests/axes.hd:45:16: ambiguous-type: a type argument has several instantiations through its bound; write it explicitly &#124; error: fft/tests/axes.hd:46:16: ambiguous-type: a type argument has several instantiations through its bound; write it explicitly |
| mistakes | programs with exactly one diagnostic | 100.0% | ≥ 95.0% | PASS | 67 of 67 |
| mistakes | one diagnostic with the expected code | 100.0% | ≥ 95.0% | PASS | 67 of 67 |
| mistakes | fix-it makes hd check pass | 53.7% | ≥ 80.0% | FAIL | 36 of 67 resolved; offer coverage 53.7% (36), first repair success 100.0% |
| mistakes | largest diagnostic text | 293 B | ≤ 240 B | FAIL | p50 141 B, p95 263 B, 3.55 first repairs/kB across 67 responses |
| mistakes | largest diagnostic JSON per program | 765 B | ≤ 240 B | FAIL | p50 303 B, p95 705 B, 1.63 first repairs/kB across 67 responses |
| answer-size | hd doc of a data type | 125 B | ≤ 1000 B | PASS |  |
| answer-size | hd doc of a payload enum | 167 B | ≤ 1000 B | PASS |  |
| answer-size | one failing hd test, text | 319 B | ≤ 800 B | PASS |  |
| answer-size | one failing test, JSON object | 139 B | ≤ 400 B | PASS |  |
| answer-size | one diagnostic, JSON object | 159 B | ≤ 600 B | PASS |  |
| determinism | inputs with byte-identical output | 8 of 8 | all identical | PASS |  |
| pathological | overlapping-from: time at 4x | 38 ms | ≤ 2000 ms | PASS |  |
| pathological | overlapping-from: peak RSS at 4x | 68.8 MB | ≤ 200.0 MB | PASS |  |
| pathological | overlapping-from: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 34.0 → 38.0 ms, start-up 17.0 ms |
| pathological | deep-blocks: time at 4x | 17 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-blocks: peak RSS at 4x | 53.5 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-blocks: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 17.0 → 17.0 ms, start-up 17.0 ms |
| pathological | deep-parens: time at 4x | 16 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-parens: peak RSS at 4x | 53.4 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-parens: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 15.0 → 16.0 ms, start-up 17.0 ms |
| pathological | method-chain: time at 4x | 19 ms | ≤ 2000 ms | PASS |  |
| pathological | method-chain: peak RSS at 4x | 62.6 MB | ≤ 200.0 MB | PASS |  |
| pathological | method-chain: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 19.0 → 19.0 ms, start-up 17.0 ms |
| pathological | iterator-chain: time at 4x | 26 ms | ≤ 2000 ms | PASS |  |
| pathological | iterator-chain: peak RSS at 4x | 56.3 MB | ≤ 200.0 MB | PASS |  |
| pathological | iterator-chain: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 21.0 → 26.0 ms, start-up 17.0 ms |
| pathological | wide-list-literal: time at 4x | 42 ms | ≤ 2000 ms | PASS |  |
| pathological | wide-list-literal: peak RSS at 4x | 79.8 MB | ≤ 200.0 MB | PASS |  |
| pathological | wide-list-literal: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 31.0 → 42.0 ms, start-up 17.0 ms |
| pathological | large-enum-match: time at 4x | 23 ms | ≤ 2000 ms | PASS |  |
| pathological | large-enum-match: peak RSS at 4x | 56.6 MB | ≤ 200.0 MB | PASS |  |
| pathological | large-enum-match: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 19.0 → 23.0 ms, start-up 17.0 ms |
| pathological | deep-generic: time at 4x | 17 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-generic: peak RSS at 4x | 53.7 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-generic: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 17.0 → 17.0 ms, start-up 17.0 ms |
| pathological | question-chain: time at 4x | 21 ms | ≤ 2000 ms | PASS |  |
| pathological | question-chain: peak RSS at 4x | 55.4 MB | ≤ 200.0 MB | PASS |  |
| pathological | question-chain: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 18.0 → 21.0 ms, start-up 17.0 ms |
| pathological | big-file: time at 4x | 106 ms | ≤ 2000 ms | PASS |  |
| pathological | big-file: peak RSS at 4x | 109.2 MB | ≤ 200.0 MB | PASS |  |
| pathological | big-file: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 64.0 → 106.0 ms, start-up 17.0 ms |
| scale | fn-items check | 4.03x | ≤ 5x | PASS | stage_copied_bytes 432170 → 1742559 (4.03x, limit 5.00x) |
| scale | fn-items fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | fn-items build | 4.02x | ≤ 5x | PASS | stage_fuel 1012381547 → 4071520375 (4.02x, limit 5.00x) |
| scale | bang-chain check | 4.02x | ≤ 5x | PASS | stage_copied_bytes 419814 → 1687277 (4.02x, limit 5.00x) |
| scale | bang-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | bang-chain build | 4.01x | ≤ 5x | PASS | stage_calls 498 → 1998 (4.01x, limit 5.00x) |
| scale | struct-items check | 4.12x | ≤ 5x | PASS | stage_fuel 155992186 → 642704136 (4.12x, limit 5.00x) |
| scale | struct-items fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | struct-items build | 4.16x | ≤ 5x | PASS | stage_fuel 624657811 → 2600547500 (4.16x, limit 5.00x) |
| scale | enum-items check | 4.07x | ≤ 5x | PASS | stage_copied_bytes 880225 → 3585724 (4.07x, limit 5.00x) |
| scale | enum-items fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | enum-items build | 4.10x | ≤ 5x | PASS | stage_copied_bytes 7063832 → 28988642 (4.10x, limit 5.00x) |
| scale | trait-items check | 4.04x | ≤ 5x | PASS | stage_fuel 630925088 → 2546270814 (4.04x, limit 5.00x) |
| scale | trait-items fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | trait-items build | 4.06x | ≤ 5x | PASS | stage_fuel 2170854904 → 8823539622 (4.06x, limit 5.00x) |
| scale | impl-methods check | 4.03x | ≤ 5x | PASS | stage_copied_bytes 540903 → 2180533 (4.03x, limit 5.00x) |
| scale | impl-methods fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | impl-methods build | 4.03x | ≤ 5x | PASS | stage_fuel 1286372979 → 5178129279 (4.03x, limit 5.00x) |
| scale | traits-of-one-struct check | 4.05x | ≤ 5x | PASS | stage_fuel 458221377 → 1857101245 (4.05x, limit 5.00x) |
| scale | traits-of-one-struct fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | traits-of-one-struct build | 4.07x | ≤ 5x | PASS | stage_fuel 1682599282 → 6850551193 (4.07x, limit 5.00x) |
| scale | impls-of-one-trait check | 4.01x | ≤ 5x | PASS | stage_copied_bytes 1128864 → 4531948 (4.01x, limit 5.00x) |
| scale | impls-of-one-trait fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | impls-of-one-trait build | 4.07x | ≤ 5x | PASS | stage_copied_bytes 10447402 → 42493751 (4.07x, limit 5.00x) |
| scale | operator-impls check | 4.04x | ≤ 5x | PASS | stage_copied_bytes 1277716 → 5160890 (4.04x, limit 5.00x) |
| scale | operator-impls fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | operator-impls build | 4.03x | ≤ 5x | PASS | stage_copied_bytes 7709740 → 31054136 (4.03x, limit 5.00x) |
| scale | derive-items check | 4.00x | ≤ 5x | PASS | stage_bodies 1750 → 7000 (4.00x, limit 5.00x) |
| scale | derive-items fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | derive-items build | 4.00x | ≤ 5x | PASS | stage_bodies 1750 → 7000 (4.00x, limit 5.00x) |
| scale | dyn-values check | 4.03x | ≤ 5x | PASS | stage_copied_bytes 1200098 → 4842292 (4.03x, limit 5.00x) |
| scale | dyn-values fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | dyn-values build | 4.14x | ≤ 5x | PASS | stage_copied_bytes 9235243 → 38206456 (4.14x, limit 5.00x) |
| scale | consts check | 4.08x | ≤ 5x | PASS | stage_copied_bytes 135024 → 550503 (4.08x, limit 5.00x) |
| scale | consts fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | consts build | 4.14x | ≤ 5x | PASS | stage_fuel 289533404 → 1197579376 (4.14x, limit 5.00x) |
| scale | local-items check | 4.04x | ≤ 5x | PASS | stage_copied_bytes 717931 → 2901795 (4.04x, limit 5.00x) |
| scale | local-items fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | local-items build | 4.22x | ≤ 5x | PASS | stage_copied_bytes 6741331 → 28460008 (4.22x, limit 5.00x) |
| scale | syntax-items check | 4.00x | ≤ 5x | PASS | stage_bodies 2601 → 10401 (4.00x, limit 5.00x) |
| scale | syntax-items fmt | 3.99x | ≤ 10x | PASS | alloc_bytes 644296 → 2570296 (3.99x, limit 10.00x) |
| scale | syntax-items build | 4.00x | ≤ 5x | PASS | stage_copied_bytes 35995513 → 144042407 (4.00x, limit 5.00x) |
| scale | struct-chain check | 4.13x | ≤ 5x | PASS | stage_fuel 93160847 → 384497652 (4.13x, limit 5.00x) |
| scale | struct-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | struct-chain-values check | 4.06x | ≤ 5x | PASS | stage_fuel 97267583 → 394604810 (4.06x, limit 5.00x) |
| scale | struct-chain-values fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | struct-chain-values build | 4.02x | ≤ 5x | PASS | stage_copies 5072 → 20372 (4.02x, limit 5.00x) |
| scale | modules check | 4.00x | ≤ 5x | PASS | stage_copied_bytes 1767971 → 7079378 (4.00x, limit 5.00x) |
| scale | modules fmt | 4.00x | ≤ 5x | PASS | allocs 22497 → 90001 (4.00x, limit 5.00x) |
| scale | modules build | 4.06x | ≤ 5x | PASS | hashes 12352 → 50104 (4.06x, limit 5.00x) |
| scale | use-names check | 4.03x | ≤ 5x | PASS | stage_fuel 251385454 → 1013918235 (4.03x, limit 5.00x) |
| scale | use-names fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | use-names build | 4.03x | ≤ 5x | PASS | stage_fuel 1079659477 → 4353453633 (4.03x, limit 5.00x) |
| scale | generic-fns check | 4.03x | ≤ 5x | PASS | stage_copied_bytes 555920 → 2242648 (4.03x, limit 5.00x) |
| scale | generic-fns fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-fns build | 4.02x | ≤ 5x | PASS | stage_copied_bytes 7289205 → 29284759 (4.02x, limit 5.00x) |
| scale | generic-params check | 4.00x | ≤ 5x | PASS | lexed_bytes 1800 → 7200 (4.00x, limit 5.00x) |
| scale | generic-params fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-params build | 4.00x | ≤ 5x | PASS | lexed_bytes 1800 → 7200 (4.00x, limit 5.00x) |
| scale | param-bounds check | 4.41x | ≤ 5x | PASS | stage_fuel 40581838 → 178843573 (4.41x, limit 5.00x) |
| scale | param-bounds fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | param-bounds build | 4.30x | ≤ 5x | PASS | stage_fuel 56890776 → 244643417 (4.30x, limit 5.00x) |
| scale | type-defaults check | 4.04x | ≤ 5x | PASS | stage_copied_bytes 1564008 → 6312616 (4.04x, limit 5.00x) |
| scale | type-defaults fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | type-defaults build | 4.04x | ≤ 5x | PASS | stage_fuel 2484727720 → 10028306504 (4.04x, limit 5.00x) |
| scale | alias-chain check | 9.57x | ≤ 5x | PASS | accepted superlinear, types.limit.type-size: stage_fuel 154487040 → 1478308412 (9.57x, limit 5.00x) |
| scale | alias-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | alias-chain build | 8.87x | ≤ 5x | PASS | accepted superlinear, types.limit.type-size: stage_fuel 176678100 → 1567352333 (8.87x, limit 5.00x) |
| scale | row-chain check | 4.09x | ≤ 5x | PASS | stage_fuel 219962283 → 899207312 (4.09x, limit 5.00x) |
| scale | row-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | row-chain build | 4.11x | ≤ 5x | PASS | stage_copied_bytes 5584622 → 22934616 (4.11x, limit 5.00x) |
| scale | row-traits check | 4.12x | ≤ 5x | PASS | stage_fuel 55736299 → 229455820 (4.12x, limit 5.00x) |
| scale | row-traits fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | row-traits build | 4.11x | ≤ 5x | PASS | stage_fuel 72557957 → 298035063 (4.11x, limit 5.00x) |
| scale | closures check | 4.28x | ≤ 5x | PASS | stage_copied_bytes 149522 → 640426 (4.28x, limit 5.00x) |
| scale | closures fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | closures build | 4.44x | ≤ 5x | PASS | stage_copied_bytes 1749073 → 7758401 (4.44x, limit 5.00x) |
| scale | generic-local-fns check | 4.16x | ≤ 5x | PASS | stage_copied_bytes 259684 → 1080442 (4.16x, limit 5.00x) |
| scale | generic-local-fns fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-local-fns build | 4.28x | ≤ 5x | PASS | stage_copied_bytes 4497614 → 19261306 (4.28x, limit 5.00x) |
| scale | let-statements check | 4.27x | ≤ 5x | PASS | stage_copied_bytes 93076 → 397573 (4.27x, limit 5.00x) |
| scale | let-statements fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | let-statements build | 4.31x | ≤ 5x | PASS | stage_copied_bytes 279201 → 1203795 (4.31x, limit 5.00x) |
| scale | matches check | 4.32x | ≤ 5x | PASS | stage_copied_bytes 289592 → 1252171 (4.32x, limit 5.00x) |
| scale | matches fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | matches build | 4.40x | ≤ 5x | PASS | stage_copied_bytes 1112169 → 4892807 (4.40x, limit 5.00x) |
| scale | enum-arms check | 4.25x | ≤ 5x | PASS | stage_copied_bytes 125142 → 532157 (4.25x, limit 5.00x) |
| scale | enum-arms fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | enum-arms build | 4.24x | ≤ 5x | PASS | stage_copied_bytes 589262 → 2499194 (4.24x, limit 5.00x) |
| scale | tuple-patterns check | 4.43x | ≤ 5x | PASS | stage_copied_bytes 156242 → 692295 (4.43x, limit 5.00x) |
| scale | tuple-patterns fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | tuple-patterns build | 4.55x | ≤ 5x | PASS | stage_copied_bytes 515609 → 2347903 (4.55x, limit 5.00x) |
| scale | range-patterns check | 4.05x | ≤ 5x | PASS | stage_copied_bytes 691383 → 2800951 (4.05x, limit 5.00x) |
| scale | range-patterns fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | range-patterns build | 4.04x | ≤ 5x | PASS | stage_fuel 1582085248 → 6385775997 (4.04x, limit 5.00x) |
| scale | wide-struct check | 4.14x | ≤ 5x | PASS | stage_copied_bytes 92449 → 382503 (4.14x, limit 5.00x) |
| scale | wide-struct fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | wide-struct build | 4.21x | ≤ 5x | PASS | stage_copied_bytes 407181 → 1712561 (4.21x, limit 5.00x) |
| scale | call-args check | 4.12x | ≤ 5x | PASS | stage_copied_bytes 5294 → 21790 (4.12x, limit 5.00x) |
| scale | call-args fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | call-args build | 4.00x | ≤ 5x | PASS | lexed_bytes 400 → 1600 (4.00x, limit 5.00x) |
| scale | binary-chain check | 4.13x | ≤ 5x | PASS | stage_copied_bytes 15813 → 65313 (4.13x, limit 5.00x) |
| scale | binary-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | binary-chain build | 4.16x | ≤ 5x | PASS | stage_copied_bytes 59892 → 248892 (4.16x, limit 5.00x) |
| scale | interpolation check | 4.34x | ≤ 5x | PASS | stage_copied_bytes 84279 → 365569 (4.34x, limit 5.00x) |
| scale | interpolation fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | interpolation build | 4.59x | ≤ 5x | PASS | stage_fuel 487856360 → 2241338454 (4.59x, limit 5.00x) |
| scale | list-literal check | 4.13x | ≤ 5x | PASS | stage_copied_bytes 37877 → 156305 (4.13x, limit 5.00x) |
| scale | list-literal fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | list-literal build | 4.10x | ≤ 5x | PASS | stage_copied_bytes 235333 → 965223 (4.10x, limit 5.00x) |
| scale | method-chain check | 4.18x | ≤ 5x | PASS | stage_copied_bytes 23374 → 97691 (4.18x, limit 5.00x) |
| scale | method-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | method-chain build | 4.00x | ≤ 5x | PASS | lexed_bytes 8000 → 32000 (4.00x, limit 5.00x) |
| scale | pipe-chain check | 4.25x | ≤ 5x | PASS | stage_copied_bytes 13169 → 55983 (4.25x, limit 5.00x) |
| scale | pipe-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | pipe-chain build | 4.00x | ≤ 5x | PASS | lexed_bytes 3500 → 14000 (4.00x, limit 5.00x) |
| scale | question-chain check | 4.50x | ≤ 5x | PASS | stage_copied_bytes 75066 → 338079 (4.50x, limit 5.00x) |
| scale | question-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | question-chain build | 4.33x | ≤ 5x | PASS | stage_copied_bytes 393571 → 1705208 (4.33x, limit 5.00x) |
| scale | if-nest check | 12.08x | ≤ 15.11x | PASS | lexed_bytes 1520 → 18368 (12.08x, limit 15.11x) |
| scale | if-nest fmt | - | ≤ 15.11x | PASS | no counter reached the floor |
| scale | if-nest build | 12.08x | ≤ 15.11x | PASS | lexed_bytes 1520 → 18368 (12.08x, limit 15.11x) |
| scale | block-nest check | 12.23x | ≤ 15.29x | PASS | lexed_bytes 2240 → 27392 (12.23x, limit 15.29x) |
| scale | block-nest fmt | - | ≤ 15.29x | PASS | no counter reached the floor |
| scale | block-nest build | 12.23x | ≤ 15.29x | PASS | lexed_bytes 2240 → 27392 (12.23x, limit 15.29x) |
| scale | for-nest check | 11.60x | ≤ 14.5x | PASS | lexed_bytes 1616 → 18752 (11.60x, limit 14.50x) |
| scale | for-nest fmt | - | ≤ 14.5x | PASS | no counter reached the floor |
| scale | for-nest build | 11.60x | ≤ 14.5x | PASS | lexed_bytes 1616 → 18752 (11.60x, limit 14.50x) |
| scale | while-nest check | 12.08x | ≤ 15.11x | PASS | lexed_bytes 1520 → 18368 (12.08x, limit 15.11x) |
| scale | while-nest fmt | - | ≤ 15.11x | PASS | no counter reached the floor |
| scale | while-nest build | 12.08x | ≤ 15.11x | PASS | lexed_bytes 1520 → 18368 (12.08x, limit 15.11x) |
| scale | match-nest check | 12.83x | ≤ 16.03x | PASS | lexed_bytes 4176 → 53568 (12.83x, limit 16.03x) |
| scale | match-nest fmt | - | ≤ 16.03x | PASS | no counter reached the floor |
| scale | match-nest build | 12.83x | ≤ 16.03x | PASS | lexed_bytes 4176 → 53568 (12.83x, limit 16.03x) |
| scale | closure-nest check | 9.16x | ≤ 11.45x | PASS | lexed_bytes 930 → 8520 (9.16x, limit 11.45x) |
| scale | closure-nest fmt | - | ≤ 11.45x | PASS | no counter reached the floor |
| scale | closure-nest build | 9.16x | ≤ 11.45x | PASS | lexed_bytes 930 → 8520 (9.16x, limit 11.45x) |
| scale | option-nest check | 4.37x | ≤ 5x | PASS | stage_copied_bytes 1703 → 7442 (4.37x, limit 5.00x) |
| scale | option-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | option-nest build | 4.25x | ≤ 5x | PASS | stage_copied_bytes 8493 → 36114 (4.25x, limit 5.00x) |
| scale | list-type-nest check | 4.11x | ≤ 5x | PASS | stage_copied_bytes 2354 → 9668 (4.11x, limit 5.00x) |
| scale | list-type-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | list-type-nest build | 4.06x | ≤ 5x | PASS | stage_fuel 296767843 → 1204788971 (4.06x, limit 5.00x) |
| scale | generic-nest check | 4.11x | ≤ 5x | PASS | stage_fuel 952754 → 3914783 (4.11x, limit 5.00x) |
| scale | generic-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-nest build | 4.16x | ≤ 5x | PASS | stage_copied_bytes 45219 → 188297 (4.16x, limit 5.00x) |
| scale | paren-nest check | 4.01x | ≤ 5x | PASS | stage_copied_bytes 496 → 1989 (4.01x, limit 5.00x) |
| scale | paren-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | paren-nest build | 4.03x | ≤ 5x | PASS | stage_fuel 1114877 → 4492690 (4.03x, limit 5.00x) |
| scale | arith-nest check | 4.42x | ≤ 5x | PASS | stage_copied_bytes 1352 → 5976 (4.42x, limit 5.00x) |
| scale | arith-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | arith-nest build | 4.40x | ≤ 5x | PASS | stage_copied_bytes 7085 → 31187 (4.40x, limit 5.00x) |
| scale | bool-nest check | 4.38x | ≤ 5x | PASS | stage_copied_bytes 1024 → 4490 (4.38x, limit 5.00x) |
| scale | bool-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | bool-nest build | 4.47x | ≤ 5x | PASS | stage_copied_bytes 4114 → 18382 (4.47x, limit 5.00x) |
| scale | bit-nest check | 4.45x | ≤ 5x | PASS | stage_copied_bytes 2699 → 12019 (4.45x, limit 5.00x) |
| scale | bit-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | bit-nest build | 4.55x | ≤ 5x | PASS | stage_copied_bytes 10210 → 46416 (4.55x, limit 5.00x) |
| scale | tuple-nest check | 4.22x | ≤ 5x | PASS | stage_copied_bytes 1995 → 8426 (4.22x, limit 5.00x) |
| scale | tuple-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | tuple-nest build | 4.13x | ≤ 5x | PASS | stage_copied_bytes 9918 → 40932 (4.13x, limit 5.00x) |
| scale | tuple-nest-string check | 4.22x | ≤ 5x | PASS | stage_copied_bytes 2032 → 8583 (4.22x, limit 5.00x) |
| scale | tuple-nest-string fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | tuple-nest-string build | 4.20x | ≤ 5x | PASS | stage_fuel 19360651 → 81381571 (4.20x, limit 5.00x) |
| scale | if-expr-nest check | 4.10x | ≤ 5x | PASS | stage_copied_bytes 773 → 3171 (4.10x, limit 5.00x) |
| scale | if-expr-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | if-expr-nest build | 4.08x | ≤ 5x | PASS | stage_copied_bytes 2917 → 11890 (4.08x, limit 5.00x) |
| scale | call-nest check | 3.77x | ≤ 5x | PASS | stage_fuel 646426 → 2436717 (3.77x, limit 5.00x) |
| scale | call-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | call-nest build | 2.80x | ≤ 5x | PASS | stage_fuel 4001793 → 11203259 (2.80x, limit 5.00x) |
| scale | index-nest check | 4.20x | ≤ 5x | PASS | stage_copied_bytes 1570 → 6593 (4.20x, limit 5.00x) |
| scale | index-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | index-nest build | 4.15x | ≤ 5x | PASS | stage_copied_bytes 10531 → 43737 (4.15x, limit 5.00x) |
| scale | fn-nest check | 10.74x | ≤ 13.42x | PASS | lexed_bytes 1824 → 19584 (10.74x, limit 13.42x) |
| scale | fn-nest fmt | - | ≤ 13.42x | PASS | no counter reached the floor |
| scale | fn-nest build | 10.74x | ≤ 13.42x | PASS | lexed_bytes 1824 → 19584 (10.74x, limit 13.42x) |
| scale | module-path-nest check | 11.49x | ≤ 14.36x | PASS | lexed_bytes 1231 → 14143 (11.49x, limit 14.36x) |
| scale | module-path-nest fmt | 9.87x | ≤ 28.72x | PASS | alloc_bytes 107587 → 1061765 (9.87x, limit 28.72x) |
| scale | module-path-nest build | 11.49x | ≤ 14.36x | PASS | lexed_bytes 1231 → 14143 (11.49x, limit 14.36x) |
| scale | nested-functions-with-a-row check | 11.66x | ≤ 14.57x | PASS | lexed_bytes 387 → 4512 (11.66x, limit 14.57x) |
| scale | nested-generic-functions check | 11.09x | ≤ 13.86x | PASS | lexed_bytes 540 → 5989 (11.09x, limit 13.86x) |
| scale | wide-functions-with-a-row check | 4.28x | ≤ 5.2x | PASS | stage_copied_bytes 45071 → 192700 (4.28x, limit 5.20x) |
| scale | ring-of-function-values check | 4.18x | ≤ 5.18x | PASS | stage_fuel 57554099 → 240387234 (4.18x, limit 5.18x) |
| scale | omitted-results check | 4.12x | ≤ 5.15x | PASS | lexed_bytes 6488 → 26740 (4.12x, limit 5.15x) |
| scale | omitted-results-from-main check | 4.12x | ≤ 5.15x | PASS | lexed_bytes 6488 → 26740 (4.12x, limit 5.15x) |
| scale | omitted-results-reading-a-binding check | 4.12x | ≤ 5.15x | PASS | lexed_bytes 6488 → 26740 (4.12x, limit 5.15x) |
| scale | omitted-results-in-a-cycle check | 4.13x | ≤ 5.15x | PASS | stage_fuel 71519955 → 295392954 (4.13x, limit 5.15x) |
| scale | omitted-results-reading-a-later-binding check | 4.12x | ≤ 5.15x | PASS | lexed_bytes 6488 → 26740 (4.12x, limit 5.15x) |
| scale | omitted-results-naming-a-later-binding check | 4.12x | ≤ 5.15x | PASS | lexed_bytes 6488 → 26740 (4.12x, limit 5.15x) |
| scale | inferred-results-and-rows check | 4.35x | ≤ 5.43x | PASS | lexed_bytes 2242 → 9742 (4.35x, limit 5.43x) |
| scale | rows-in-a-ring check | 4.07x | ≤ 5.08x | PASS | lexed_bytes 14668 → 59668 (4.07x, limit 5.08x) |
| scale | rows-through-a-hub check | 4.08x | ≤ 5.07x | PASS | stage_copied_bytes 269215 → 1099196 (4.08x, limit 5.07x) |
| scale | rows-in-a-call-cycle check | 4.21x | ≤ 5.19x | PASS | stage_fuel 42684783 → 179497477 (4.21x, limit 5.19x) |
| scale | rows-in-a-wide-call-cycle check | 4.26x | ≤ 5.32x | PASS | lexed_bytes 34720 → 147820 (4.26x, limit 5.32x) |
| scale | rows-callee-first check | 4.21x | ≤ 5.19x | PASS | stage_fuel 42621273 → 179247034 (4.21x, limit 5.19x) |
| scale | rows-callee-first-wide check | 4.21x | ≤ 5.26x | PASS | lexed_bytes 35224 → 148324 (4.21x, limit 5.26x) |
| scale | same-named-methods check | 4.08x | ≤ 5.05x | PASS | stage_fuel 293429863 → 1197714511 (4.08x, limit 5.05x) |
| scale | generic-aliases check | 5.22x | ≤ 5.54x | PASS | stage_fuel 8444637 → 44101528 (5.22x, limit 5.54x) |
| scale | generic-aliases-unmet check | 5.51x | ≤ 5.54x | PASS | stage_fuel 9141275 → 50344947 (5.51x, limit 5.54x) |
| scale | generic-aliases-of-a-type check | 5.09x | ≤ 5.54x | PASS | stage_fuel 9401932 → 47881286 (5.09x, limit 5.54x) |
| scale | aliases-past-the-depth check | 4.41x | ≤ 5.32x | PASS | allocs 56451 → 248704 (4.41x, limit 5.32x) |
| scale | public-aliases-past-the-depth check | 4.41x | ≤ 5.28x | PASS | allocs 56451 → 248703 (4.41x, limit 5.28x) |
| scale | chain-of-structs check | 4.20x | ≤ 5.25x | PASS | lexed_bytes 14228 → 59727 (4.20x, limit 5.25x) |
| scale | chain-of-generic-structs check | 4.09x | ≤ 5.11x | PASS | lexed_bytes 19166 → 78416 (4.09x, limit 5.11x) |
| scale | users-of-a-growing-struct check | 4.29x | ≤ 5.35x | PASS | stage_fuel 7696756 → 33047754 (4.29x, limit 5.35x) |
| scale | calls-on-a-growing-struct check | 4.11x | ≤ 5.12x | PASS | stage_copied_bytes 42288 → 173688 (4.11x, limit 5.12x) |
| scale | ring-of-growing-structs check | 4.24x | ≤ 5.3x | PASS | lexed_bytes 5562 → 23562 (4.24x, limit 5.30x) |
| scale | ring-of-structs check | 4.22x | ≤ 5.18x | PASS | stage_fuel 30616086 → 129213071 (4.22x, limit 5.18x) |
| scale | chain-of-moved-structs check | 4.31x | ≤ 5.38x | PASS | lexed_bytes 6880 → 29630 (4.31x, limit 5.38x) |
| scale | chain-of-moved-newtypes check | 4.34x | ≤ 5.43x | PASS | lexed_bytes 5776 → 25076 (4.34x, limit 5.43x) |
| scale | chain-into-a-ring-of-structs check | 4.15x | ≤ 5.18x | PASS | lexed_bytes 5530 → 22930 (4.15x, limit 5.18x) |
| scale | comb-of-struct-rings check | 4.15x | ≤ 5.19x | PASS | lexed_bytes 18266 → 75866 (4.15x, limit 5.19x) |
| scale | doubled-references check | 4.53x | ≤ 5.66x | PASS | lexed_bytes 374 → 1694 (4.53x, limit 5.66x) |
| scale | chain-of-list-types check | 4.61x | ≤ 5.62x | PASS | stage_copied_bytes 3613 → 16670 (4.61x, limit 5.62x) |
| scale | doubled-open-literals check | 4.57x | ≤ 5.66x | PASS | stage_copied_bytes 2149 → 9816 (4.57x, limit 5.66x) |
| scale | doubled-tuple-in-a-generic-call check | 4.57x | ≤ 5.66x | PASS | stage_copied_bytes 2149 → 9823 (4.57x, limit 5.66x) |
| scale | doubled-tuple-through-aliases check | 4.52x | ≤ 5.66x | PASS | lexed_bytes 749 → 3389 (4.52x, limit 5.66x) |
| scale | doubled-projection check | 4.33x | ≤ 5.42x | PASS | lexed_bytes 540 → 2340 (4.33x, limit 5.42x) |
| scale | doubled-parameter check | 4.33x | ≤ 5.42x | PASS | lexed_bytes 540 → 2340 (4.33x, limit 5.42x) |
| scale | doubled-struct-at-wire check | 4.58x | ≤ 5.57x | PASS | stage_copied_bytes 2299 → 10521 (4.58x, limit 5.57x) |
| scale | doubled-struct-at-a-marker check | 4.58x | ≤ 5.57x | PASS | stage_copied_bytes 2299 → 10521 (4.58x, limit 5.57x) |
| scale | nest-of-generic-calls check | 5.32x | ≤ 6.5x | PASS | stage_fuel 686111 → 3647421 (5.32x, limit 6.50x) |
| scale | nest-of-a-parameter check | 5.35x | ≤ 6.5x | PASS | stage_fuel 679681 → 3633705 (5.35x, limit 6.50x) |
| scale | nest-of-nine-parameters check | 5.20x | ≤ 6.5x | PASS | stage_copied_bytes 1129 → 5875 (5.20x, limit 6.50x) |
| scale | aliases-that-do-not-copy check | 7.31x | ≤ 5.59x | PASS | known superlinear, #3384: stage_copied_bytes 23796 → 173885 (7.31x, limit 5.59x) |
| scale | variants-with-shared-data check | 4.26x | ≤ 5.32x | PASS | lexed_bytes 10744 → 45744 (4.26x, limit 5.32x) |
| scale | self-recursive-bounds check | 4.35x | ≤ 5.43x | PASS | lexed_bytes 568 → 2468 (4.35x, limit 5.43x) |
| scale | wide-local-headers check | 4.38x | ≤ 5.48x | PASS | lexed_bytes 1464 → 6414 (4.38x, limit 5.48x) |
| scale | nested-local-headers check | 9.92x | ≤ 12.4x | PASS | lexed_bytes 288 → 2858 (9.92x, limit 12.40x) |
| scale | wide-header-outlives check | 4.18x | ≤ 5.21x | PASS | stage_fuel 21418060 → 89577701 (4.18x, limit 5.21x) |
| scale | deep-header-outlives check | 6.13x | ≤ 7.5x | PASS | stage_fuel 1232648 → 7552233 (6.13x, limit 7.50x) |
| scale | marker-of-growing-enums check | 4.44x | ≤ 5.38x | PASS | stage_fuel 564588756 → 2504619287 (4.44x, limit 5.38x) |
| scale | marker-that-enums-lack check | 4.44x | ≤ 5.38x | PASS | stage_fuel 567916229 → 2519696565 (4.44x, limit 5.38x) |
| scale | derived-types check | 4.17x | ≤ 5.21x | PASS | lexed_bytes 23848 → 99448 (4.17x, limit 5.21x) |
| scale | local-types check | 4.06x | ≤ 5.08x | PASS | lexed_bytes 30570 → 124170 (4.06x, limit 5.08x) |
| scale | nested-ifs check | 12.72x | ≤ 15.89x | PASS | lexed_bytes 1816 → 23092 (12.72x, limit 15.89x) |
| scale | nested-matches check | 13.99x | ≤ 17.49x | PASS | lexed_bytes 1480 → 20710 (13.99x, limit 17.49x) |
| scale | nested-closures check | 11.47x | ≤ 14.33x | PASS | lexed_bytes 688 → 7888 (11.47x, limit 14.33x) |
| scale | nested-functions check | 10.64x | ≤ 13.3x | PASS | lexed_bytes 784 → 8344 (10.64x, limit 13.30x) |
| scale | nested-loops check | 12.50x | ≤ 15.63x | PASS | lexed_bytes 1864 → 23302 (12.50x, limit 15.63x) |
| scale | nested-parentheses check | 4.28x | ≤ 5.22x | PASS | stage_copied_bytes 1054 → 4510 (4.28x, limit 5.22x) |
| scale | long-sum check | 4.15x | ≤ 5.01x | PASS | stage_copied_bytes 33207 → 137720 (4.15x, limit 5.01x) |
| scale | long-list check | 4.18x | ≤ 5.01x | PASS | stage_copied_bytes 80415 → 335950 (4.18x, limit 5.01x) |
| scale | many-statements check | 4.30x | ≤ 5.06x | PASS | stage_copied_bytes 89034 → 382591 (4.30x, limit 5.06x) |
| scale | generic-calls check | 4.13x | ≤ 5.03x | PASS | stage_copied_bytes 19486 → 80537 (4.13x, limit 5.03x) |
| scale | deferred-questions check | 4.38x | ≤ 5.03x | PASS | stage_copied_bytes 50012 → 219143 (4.38x, limit 5.03x) |
| scale | literals-solved-later check | 4.22x | ≤ 5.16x | PASS | stage_copied_bytes 47829 → 201768 (4.22x, limit 5.16x) |
| scale | many-mutable-locals check | 4.23x | ≤ 5.17x | PASS | stage_copied_bytes 138961 → 587288 (4.23x, limit 5.17x) |
| scale | using-bindings check | 4.07x | ≤ 5.09x | PASS | lexed_bytes 37486 → 152686 (4.07x, limit 5.09x) |
| scale | function-values-used-widely check | 4.22x | ≤ 5.08x | PASS | stage_copied_bytes 9413 → 39713 (4.22x, limit 5.08x) |
| scale | function-values-used-deeply check | 8.81x | ≤ 24.23x | PASS | stage_copied_bytes 193 → 1700 (8.81x, limit 24.23x) |
| scale | chain-of-function-values check | 4.22x | ≤ 5.15x | PASS | stage_copied_bytes 41941 → 176809 (4.22x, limit 5.15x) |
| scale | closure-choices-of-4 check | 12.83x | ≤ 16.04x | PASS | lexed_bytes 240 → 3080 (12.83x, limit 16.04x) |
| scale | closure-choices-of-12 check | 12.83x | ≤ 16.04x | PASS | lexed_bytes 240 → 3080 (12.83x, limit 16.04x) |
| scale | pushes-to-top-level-lists check | 4.19x | ≤ 5.15x | PASS | stage_copied_bytes 148238 → 621835 (4.19x, limit 5.15x) |
| scale | chain-of-constants check | 4.33x | ≤ 5.41x | PASS | lexed_bytes 8254 → 35754 (4.33x, limit 5.41x) |
| scale | top-level-constants check | 4.24x | ≤ 5.3x | PASS | lexed_bytes 38155 → 161655 (4.24x, limit 5.30x) |
| scale | wide-const-inference check | 5.11x | ≤ 6.4x | PASS | stage_copied_bytes 396 → 2024 (5.11x, limit 6.40x) |
| scale | deep-const-inference check | 6.69x | ≤ 8.15x | PASS | stage_fuel 1185484 → 7932964 (6.69x, limit 8.15x) |
| scale | const-inference-of-a-local-function check | 4.14x | ≤ 5.03x | PASS | stage_copied_bytes 17114 → 70837 (4.14x, limit 5.03x) |
| scale | const-inference-across-bodies check | 4.04x | ≤ 5.06x | PASS | lexed_bytes 15766 → 63766 (4.04x, limit 5.06x) |
| scale | prefix-operators check | 4.19x | ≤ 5.01x | PASS | stage_copied_bytes 10376 → 43465 (4.19x, limit 5.01x) |
| scale | joined-list check | 4.47x | ≤ 5.59x | PASS | lexed_bytes 2882 → 12882 (4.47x, limit 5.59x) |
| scale | newtype-constructors check | 4.11x | ≤ 5.12x | PASS | stage_copied_bytes 103230 → 423956 (4.11x, limit 5.12x) |
| scale | nested-newtype-constructors check | 6.21x | ≤ 7.5x | PASS | stage_copied_bytes 33647 → 208808 (6.21x, limit 7.50x) |
| scale | function-arguments-across-bodies check | 4.14x | ≤ 5.15x | PASS | stage_fuel 89269485 → 369348992 (4.14x, limit 5.15x) |
| scale | function-arguments-nested check | 6.35x | ≤ 7.5x | PASS | stage_copied_bytes 381 → 2421 (6.35x, limit 7.50x) |
| scale | calls-that-know-their-caller check | 4.26x | ≤ 5.01x | PASS | stage_copied_bytes 166668 → 709289 (4.26x, limit 5.01x) |
| scale | small-functions check | 4.03x | ≤ 5.03x | PASS | stage_copied_bytes 265651 → 1070593 (4.03x, limit 5.03x) |
| scale | many-fields check | 4.17x | ≤ 5.21x | PASS | lexed_bytes 17218 → 71718 (4.17x, limit 5.21x) |
| scale | wide-values-compared check | 4.06x | ≤ 5.08x | PASS | lexed_bytes 18598 → 75598 (4.06x, limit 5.08x) |
| scale | match-of-an-enum check | 4.20x | ≤ 5.25x | PASS | lexed_bytes 14186 → 59553 (4.20x, limit 5.25x) |
| scale | wide-exhaustive-match check | 4.28x | ≤ 5.35x | PASS | lexed_bytes 14622 → 62622 (4.28x, limit 5.35x) |
| scale | deep-exhaustive-match check | 14.16x | ≤ 17.7x | PASS | lexed_bytes 33225 → 470431 (14.16x, limit 17.70x) |
| scale | match-of-tuples check | 4.29x | ≤ 5.26x | PASS | stage_copied_bytes 87011 → 373608 (4.29x, limit 5.26x) |
| scale | match-of-structs check | 4.28x | ≤ 5.19x | PASS | stage_copied_bytes 92510 → 396130 (4.28x, limit 5.19x) |
| scale | match-of-literals check | 4.36x | ≤ 5.25x | PASS | stage_copied_bytes 154639 → 673883 (4.36x, limit 5.25x) |
| scale | match-of-strings check | 4.36x | ≤ 5.22x | PASS | stage_copied_bytes 173389 → 755633 (4.36x, limit 5.22x) |
| scale | match-of-negative-floats check | 4.24x | ≤ 5.18x | PASS | stage_copied_bytes 88994 → 377696 (4.24x, limit 5.18x) |
| scale | match-with-guards check | 4.37x | ≤ 5.17x | PASS | stage_copied_bytes 61175 → 267120 (4.37x, limit 5.17x) |
| scale | match-of-literals-and-ranges check | 4.31x | ≤ 5.36x | PASS | stage_copied_bytes 91539 → 394580 (4.31x, limit 5.36x) |
| scale | nest-of-tuples check | 4.84x | ≤ 5.72x | PASS | stage_copied_bytes 1516 → 7334 (4.84x, limit 5.72x) |
| scale | nest-of-options check | 4.87x | ≤ 5.58x | PASS | stage_copied_bytes 1381 → 6730 (4.87x, limit 5.58x) |
| scale | nest-of-referenced-patterns check | 4.96x | ≤ 5.85x | PASS | stage_copied_bytes 3063 → 15203 (4.96x, limit 5.85x) |
| scale | match-of-two-arms-per-column check | 3.44x | ≤ 50.88x | PASS | lexed_bytes 914 → 3144 (3.44x, limit 50.88x) |
| scale | local-traits-of-one-method check | 4.18x | ≤ 5.15x | PASS | stage_fuel 146505387 → 612417541 (4.18x, limit 5.15x) |
| scale | bounded-traits-of-one-method check | 4.20x | ≤ 5.24x | PASS | lexed_bytes 36336 → 152436 (4.20x, limit 5.24x) |
| scale | inherent-members-of-one-name check | 4.10x | ≤ 5.05x | PASS | stage_fuel 224898766 → 921377931 (4.10x, limit 5.05x) |
| scale | same-name-traits check | 4.20x | ≤ 5.25x | PASS | lexed_bytes 21292 → 89392 (4.20x, limit 5.25x) |
| scale | calls-of-one-trait check | 4.18x | ≤ 5.23x | PASS | lexed_bytes 10748 → 44948 (4.18x, limit 5.23x) |
| scale | calls-beside-a-blanket check | 4.18x | ≤ 5.23x | PASS | lexed_bytes 10748 → 44948 (4.18x, limit 5.23x) |
| scale | struct-of-many-traits check | 4.23x | ≤ 5.28x | PASS | lexed_bytes 11712 → 49512 (4.23x, limit 5.28x) |
| scale | bound-dispatch check | 4.06x | ≤ 5.08x | PASS | lexed_bytes 18994 → 77194 (4.06x, limit 5.08x) |
| scale | trait-value-dispatch check | 4.07x | ≤ 5.09x | PASS | lexed_bytes 23244 → 94644 (4.07x, limit 5.09x) |
| scale | nested-method-choice check | 5.02x | ≤ 5.94x | PASS | stage_copied_bytes 887 → 4451 (5.02x, limit 5.94x) |
| scale | instance-per-argument check | 4.79x | ≤ 5.22x | PASS | stage_fuel 116391453 → 557990032 (4.79x, limit 5.22x) |
| scale | method-calls-through-bounds check | 4.54x | ≤ 5.34x | PASS | stage_fuel 39154261 → 177786888 (4.54x, limit 5.34x) |
| scale | associated-calls-through-bounds check | 4.34x | ≤ 5.36x | PASS | stage_fuel 32310514 → 140260725 (4.34x, limit 5.36x) |
| scale | row-of-traits-reversed check | 4.24x | ≤ 5.3x | PASS | lexed_bytes 7220 → 30620 (4.24x, limit 5.30x) |
| scale | failing-calls-of-shared-traits check | 4.32x | ≤ 5.24x | PASS | allocs 394 → 1703 (4.32x, limit 5.24x) |
| scale | failing-calls-of-own-traits check | 4.32x | ≤ 5.27x | PASS | allocs 394 → 1703 (4.32x, limit 5.27x) |
| scale | opaque-results check | 4.54x | ≤ 5.68x | PASS | lexed_bytes 244 → 1108 (4.54x, limit 5.68x) |
| scale | supplied-requirements check | 4.25x | ≤ 5.08x | PASS | stage_copied_bytes 19574 → 83231 (4.25x, limit 5.08x) |
| scale | supplied-requirements-under-providers check | 6.17x | ≤ 7.71x | PASS | lexed_bytes 3156 → 19476 (6.17x, limit 7.71x) |
| scale | supplied-requirements-across-bodies check | 5.03x | ≤ 5.23x | PASS | stage_fuel 93325923 → 469662457 (5.03x, limit 5.23x) |
| scale | competing-scopes check | 4.27x | ≤ 5.15x | PASS | stage_copied_bytes 62006 → 264955 (4.27x, limit 5.15x) |
| scale | constrained-competing-scopes check | 4.41x | ≤ 5.15x | PASS | stage_copied_bytes 121909 → 537084 (4.41x, limit 5.15x) |
| scale | wide-outlives check | 4.53x | ≤ 5.2x | PASS | stage_fuel 66843908 → 303066831 (4.53x, limit 5.20x) |
| scale | deep-outlives check | 6.56x | ≤ 8.21x | PASS | lexed_bytes 234 → 1536 (6.56x, limit 8.21x) |
| scale | wide-outlives-with-constants check | 4.45x | ≤ 5.18x | PASS | stage_fuel 77307943 → 343970357 (4.45x, limit 5.18x) |
| scale | deep-outlives-with-constants check | 6.44x | ≤ 8.04x | PASS | lexed_bytes 303 → 1950 (6.44x, limit 8.04x) |
| scale | wide-outlives-by-head check | 4.90x | ≤ 5.21x | PASS | stage_fuel 69814120 → 341907854 (4.90x, limit 5.21x) |
| scale | deep-outlives-by-head check | 6.90x | ≤ 8.21x | PASS | stage_fuel 1927894 → 13307789 (6.90x, limit 8.21x) |
| scale | wide-outlives-by-argument check | 5.06x | ≤ 5.19x | PASS | stage_fuel 69810419 → 353473111 (5.06x, limit 5.19x) |
| scale | deep-outlives-by-argument check | 7.00x | ≤ 7.5x | PASS | stage_fuel 2684532 → 18800008 (7.00x, limit 7.50x) |
| scale | conversions-with-outlives check | 4.27x | ≤ 5.2x | PASS | stage_copied_bytes 14342 → 61310 (4.27x, limit 5.20x) |
| scale | conversions-with-deep-outlives check | 6.14x | ≤ 7.68x | PASS | lexed_bytes 234 → 1437 (6.14x, limit 7.68x) |
| scale | copies-that-close check | 4.21x | ≤ 5.26x | PASS | lexed_bytes 2246 → 9446 (4.21x, limit 5.26x) |
| scale | copies-that-do-not-close check | 4.30x | ≤ 5.26x | PASS | stage_copied_bytes 7401 → 31844 (4.30x, limit 5.26x) |
| scale | element-loans check | 4.21x | ≤ 5.26x | PASS | lexed_bytes 4394 → 18494 (4.21x, limit 5.26x) |
| scale | element-pushes check | 4.20x | ≤ 5.08x | PASS | stage_copied_bytes 21322 → 89593 (4.20x, limit 5.08x) |
| scale | reference-calls check | 4.23x | ≤ 5.08x | PASS | stage_copied_bytes 10939 → 46319 (4.23x, limit 5.08x) |
| scale | loans-of-one-local check | 4.19x | ≤ 5.11x | PASS | stage_copied_bytes 37092 → 155552 (4.19x, limit 5.11x) |
| scale | exclusive-loan-beside-patterns check | 4.95x | ≤ 5.85x | PASS | stage_copied_bytes 3075 → 15226 (4.95x, limit 5.85x) |
| scale | exclusive-loan-in-loops check | 4.88x | ≤ 6.03x | PASS | stage_fuel 2115778 → 10330766 (4.88x, limit 6.03x) |
| scale | views-of-many-enums check | 4.07x | ≤ 5.09x | PASS | lexed_bytes 15628 → 63628 (4.07x, limit 5.09x) |
| scale | crossing-closures check | 4.17x | ≤ 5.21x | PASS | lexed_bytes 5868 → 24468 (4.17x, limit 5.21x) |
| scale | many-traits-from-modules check | 4.25x | ≤ 5.31x | PASS | lexed_bytes 8904 → 37854 (4.25x, limit 5.31x) |
| scale | modules-of-one-type check | 4.28x | ≤ 5.21x | PASS | stage_fuel 105894775 → 453303607 (4.28x, limit 5.21x) |
| scale | chain-of-modules check | 4.31x | ≤ 5.2x | PASS | stage_fuel 92302770 → 397571821 (4.31x, limit 5.20x) |
| scale | chain-of-modules-with-a-trait check | 4.28x | ≤ 5.18x | PASS | stage_fuel 110153915 → 471367604 (4.28x, limit 5.18x) |
| scale | chain-of-modules-with-one-trait check | 4.25x | ≤ 5.17x | PASS | stage_fuel 153787595 → 652944520 (4.25x, limit 5.17x) |
| scale | chain-of-modules-with-own-traits check | 5.16x | ≤ 5.22x | PASS | stage_fuel 214796504 → 1108109403 (5.16x, limit 5.22x) |
| scale | linted-derives-of-a-ring-of-modules lint | 4.31x | ≤ 5.24x | PASS | stage_fuel 317939244 → 1368874985 (4.31x, limit 5.24x) |
| scale | linted-bodies lint | 4.14x | ≤ 5.18x | PASS | lexed_bytes 8008 → 33158 (4.14x, limit 5.18x) |
| scale | nested-functions build | 11.66x | ≤ 14.57x | PASS | lexed_bytes 387 → 4512 (11.66x, limit 14.57x) |
| scale | wide-functions build | 4.35x | ≤ 5.26x | PASS | module_bytes 14825 → 64442 (4.35x, limit 5.26x) |
| scale | ring-of-function-values build | 4.23x | ≤ 5.24x | PASS | module_bytes 10866 → 45929 (4.23x, limit 5.24x) |
| scale | chain-of-omitted-results build | 4.33x | ≤ 5.42x | PASS | lexed_bytes 1186 → 5138 (4.33x, limit 5.42x) |
| scale | moves-and-borrows build | 4.27x | ≤ 5.34x | PASS | lexed_bytes 6142 → 26242 (4.27x, limit 5.34x) |
| scale | captures build | 4.23x | ≤ 5.14x | PASS | stage_fuel 152935489 → 646448078 (4.23x, limit 5.14x) |
| scale | captures-of-siblings build | 4.18x | ≤ 5.23x | PASS | lexed_bytes 4044 → 16924 (4.18x, limit 5.23x) |
| scale | inputs-of-a-function-value build | 5.51x | ≤ 6.89x | PASS | lexed_bytes 290 → 1598 (5.51x, limit 6.89x) |
| scale | copied-inputs-of-a-function-value build | 5.52x | ≤ 6.91x | PASS | lexed_bytes 2385 → 13176 (5.52x, limit 6.91x) |
| scale | copies-of-inputs build | 6.30x | ≤ 7.87x | PASS | lexed_bytes 2079 → 13094 (6.30x, limit 7.87x) |
| scale | waits-with-results build | 4.68x | ≤ 5.52x | PASS | stage_fuel 329191022 → 1539411270 (4.68x, limit 5.52x) |
| scale | waits-in-a-row build | 4.71x | ≤ 5.03x | PASS | stage_fuel 330551394 → 1556070110 (4.71x, limit 5.03x) |
| scale | waits-that-stay-live build | 4.48x | ≤ 5.4x | PASS | stage_fuel 160019890 → 716129784 (4.48x, limit 5.40x) |
| scale | waits-under-two-loops build | 4.39x | ≤ 5.22x | PASS | stage_fuel 2743452274 → 12054252055 (4.39x, limit 5.22x) |
| scale | waits-under-twenty-loops build | 4.36x | ≤ 5.07x | PASS | stage_fuel 2837432789 → 12371317831 (4.36x, limit 5.07x) |
| scale | loops-around-waits build | 1.06x | ≤ 1.25x | PASS | stage_fuel 3383803229 → 3585669555 (1.06x, limit 1.25x) |
| scale | loops-around-values build | 1.11x | ≤ 1.25x | PASS | stage_fuel 1353842367 → 1507927006 (1.11x, limit 1.25x) |
| scale | else-if-past-live-values build | 4.39x | ≤ 5.26x | PASS | stage_copied_bytes 680283 → 2985375 (4.39x, limit 5.26x) |
| scale | live-strings build | 4.36x | ≤ 5.13x | PASS | stage_copied_bytes 3377529 → 14733393 (4.36x, limit 5.13x) |
| scale | partial-drops build | 4.29x | ≤ 5.02x | PASS | stage_copied_bytes 410221 → 1759708 (4.29x, limit 5.02x) |
| scale | if-values build | 4.22x | ≤ 5.03x | PASS | stage_copied_bytes 186564 → 787834 (4.22x, limit 5.03x) |
| scale | ifs-of-and build | 4.35x | ≤ 5.03x | PASS | stage_copied_bytes 236063 → 1026197 (4.35x, limit 5.03x) |
| scale | ifs-of-or build | 4.35x | ≤ 5.03x | PASS | stage_copied_bytes 237055 → 1030189 (4.35x, limit 5.03x) |
| scale | ifs-of-not build | 4.40x | ≤ 5.03x | PASS | stage_copied_bytes 249729 → 1098984 (4.40x, limit 5.03x) |
| scale | whiles-of-and build | 4.49x | ≤ 5.03x | PASS | stage_copied_bytes 283470 → 1273568 (4.49x, limit 5.03x) |
| scale | if-elses-of-or build | 4.43x | ≤ 5.03x | PASS | stage_copied_bytes 341957 → 1514787 (4.43x, limit 5.03x) |
| scale | continues-of-and build | 4.54x | ≤ 5.03x | PASS | stage_copied_bytes 390616 → 1774045 (4.54x, limit 5.03x) |
| scale | dispatch-on-literals build | 4.42x | ≤ 5.09x | PASS | stage_copied_bytes 15217320 → 67230792 (4.42x, limit 5.09x) |
| scale | dispatch-on-strings build | 4.41x | ≤ 5.08x | PASS | module_bytes 76958 → 339462 (4.41x, limit 5.08x) |
| scale | matches-through-a-reference build | 4.56x | ≤ 5.07x | PASS | stage_copied_bytes 537059 → 2446346 (4.56x, limit 5.07x) |
| scale | closures-in-a-closure build | 4.46x | ≤ 5.08x | PASS | stage_copied_bytes 957911 → 4271191 (4.46x, limit 5.08x) |
| scale | closures-twenty-deep build | 4.44x | ≤ 5.04x | PASS | stage_copied_bytes 998761 → 4432461 (4.44x, limit 5.04x) |
| scale | joins-of-comparisons build | 4.41x | ≤ 5.05x | PASS | stage_copied_bytes 701231 → 3091463 (4.41x, limit 5.05x) |
| scale | deep-joins-of-comparisons build | 4.78x | ≤ 5.03x | PASS | stage_copied_bytes 5597124 → 26755148 (4.78x, limit 5.03x) |
| scale | depth-of-joins build | 6.83x | ≤ 7.64x | PASS | stage_copied_bytes 3315033 → 22648335 (6.83x, limit 7.64x) |
| scale | closures-with-strings build | 4.26x | ≤ 5.28x | PASS | stage_copied_bytes 548949 → 2340412 (4.26x, limit 5.28x) |
| scale | chain-of-structs build | 4.32x | ≤ 5.4x | PASS | lexed_bytes 6447 → 27846 (4.32x, limit 5.40x) |
| scale | chain-of-counted-structs build | 4.36x | ≤ 5.36x | PASS | module_bytes 12474 → 54442 (4.36x, limit 5.36x) |
| scale | chain-of-counted-structs build --release | 5.18x | ≤ 5.36x | PASS | stage_copied_bytes 1193284 → 6184674 (5.18x, limit 5.36x) |
| scale | chain-of-structs-by-value build | 4.35x | ≤ 5.36x | PASS | module_bytes 4104 → 17838 (4.35x, limit 5.36x) |
| scale | moved-fields build | 4.94x | ≤ 5.35x | PASS | stage_fuel 164322853 → 811709686 (4.94x, limit 5.35x) |
| scale | moved-fields-of-a-local build | 4.97x | ≤ 5.35x | PASS | stage_fuel 159700109 → 793086914 (4.97x, limit 5.35x) |
| scale | doubled-value build | 7.53x | ≤ 9.24x | PASS | stage_copied_bytes 42092 → 316912 (7.53x, limit 9.24x) |
| scale | doubled-value-returned build | 7.53x | ≤ 9.2x | PASS | stage_copied_bytes 42248 → 318036 (7.53x, limit 9.20x) |
| scale | doubled-value build --release | 2.83x | ≤ 3.08x | PASS | stage_copies 373 → 1057 (2.83x, limit 3.08x) |
| scale | list-of-a-doubled-byte build | 7.21x | ≤ 8.05x | PASS | allocs 431 → 3107 (7.21x, limit 8.05x) |
| scale | list-of-a-doubled-byte build --release | 10.17x | ≤ 8.05x | PASS | known superlinear, #3384: allocs 494 → 5023 (10.17x, limit 8.05x) |
| scale | structs-of-lists build --release | 4.08x | ≤ 5.09x | PASS | lexed_bytes 90218 → 367718 (4.08x, limit 5.09x) |
| scale | cloned-structs-of-lists build | 4.20x | ≤ 5.25x | PASS | lexed_bytes 5670 → 23820 (4.20x, limit 5.25x) |
| scale | powers build | 4.32x | ≤ 5x | PASS | stage_copied_bytes 704552 → 3046185 (4.32x, limit 5.00x) |
| scale | links-of-methods build | 4.00x | ≤ 5x | PASS | lexed_bytes 23485 → 93985 (4.00x, limit 5.00x) |
| scale | minus-signs build | 4.29x | ≤ 5x | PASS | stage_copied_bytes 261001 → 1119612 (4.29x, limit 5.00x) |
| scale | reads-of-references build | 4.30x | ≤ 5x | PASS | stage_copied_bytes 129861 → 558428 (4.30x, limit 5.00x) |
| scale | staircase-match build | 10.04x | ≤ 12.55x | PASS | lexed_bytes 118 → 1185 (10.04x, limit 12.55x) |
| scale | widening-sites check | 6.43x | ≤ 7.5x | PASS | stage_copied_bytes 1079 → 6937 (6.43x, limit 7.50x) |
| scale | doubled-declarations check | 4.40x | ≤ 5.5x | PASS | lexed_bytes 1547 → 6808 (4.40x, limit 5.50x) |
| scale | aliases-top-first check | 4.71x | ≤ 5.27x | PASS | allocs 32416 → 152580 (4.71x, limit 5.27x) |
| scale | wrong-results check | 4.11x | ≤ 5.14x | PASS | lexed_bytes 123846 → 508846 (4.11x, limit 5.14x) |
| scale | unknown-names-in-a-local-function check | 4.06x | ≤ 5.07x | PASS | lexed_bytes 122692 → 497692 (4.06x, limit 5.07x) |
| scale | unknown-types-of-fields check | 4.09x | ≤ 5.11x | PASS | lexed_bytes 58296 → 238296 (4.09x, limit 5.11x) |
| scale | tested-modules test | 4.12x | ≤ 5.15x | PASS | lexed_bytes 38826 → 160026 (4.12x, limit 5.15x) |
| scale | test-of-a-chain-of-modules test | 4.21x | ≤ 5.26x | PASS | lexed_bytes 39704 → 167205 (4.21x, limit 5.26x) |
| scale | aliases-at-the-type-depth check | ok | as expected | PASS | n = 1000 |
| scale | aliases-past-the-type-depth check | ok | as expected | PASS | n = 1001 |
| scale | value-at-the-type-depth check | ok | as expected | PASS | n = 1000 |
| scale | value-past-the-type-depth check | ok | as expected | PASS | n = 1001 |
| scale | weakened-lists check | ok | as expected | PASS | n = 990 |
| scale | links-past-the-limit check | ok | as expected | PASS | n = 10001 |
| scale | prefixes-past-the-limit check | ok | as expected | PASS | n = 10001 |
| scale | powers-past-the-limit check | ok | as expected | PASS | n = 10001 |
| scale | generic-parameters-past-the-limit check | ok | as expected | PASS | n = 70000 |
| scale | global-past-the-value-size build | ok | as expected | PASS | n = 29 |
| scale | global-far-past-the-value-size build | ok | as expected | PASS | n = 130 |
| scale | nested-list-in-a-generic build | ok | as expected | PASS | n = 64 |
| scale | match-at-the-work-limit check | ok | as expected | PASS | n = 4194304 |
| scale | match-past-the-work-limit check | ok | as expected | PASS | n = 4194305 |
| scale | match-of-a-formula check | ok | as expected | PASS | n = 30 |
| scale | file-at-the-size-limit check | ok | as expected | PASS | n = 16777216 |
| scale | file-past-the-size-limit check | ok | as expected | PASS | n = 16777217 |
| scale | one-table build | ok | as expected | PASS | n = 65520 |
| scale | two-tables build | ok | as expected | PASS | n = 65521 |
| scale | table-of-an-enum build | ok | as expected | PASS | n = 65521 |
| scale | two-tables-of-an-enum build | ok | as expected | PASS | n = 65522 |
| scale | coverage: node kinds | 122/122 | 122/122 | PASS | exempt: Error |
| scale | coverage: node kinds repeated | 113/122 | reported | PASS | in no repeat shape: ReturnStmt, RangeExpr, LogicalOrExpr, LogicalAndExpr, BitwiseOrExpr, BitwiseXorExpr, BitwiseAndExpr, ShiftExpr, WhileExpr; exempt: Error |
| scale | coverage: node kinds nested | 59/122 | reported | PASS | in no nest shape: EnumDecl, TraitDecl, ImplDecl, TypeDecl, TestsBlock, Decorator, DefaultValue, ConstParameter, LifetimeParameter, BoundList, WhereClause, WhereBound, TypeDefault, ConstArgument, AssociatedTypeBinding, NamedArgument, EmbeddedField, EnumVariant, VariantSharedData, AssociatedTypeDecl, Derivation, DiscardStmt, BreakStmt, ContinueStmt, UsingStmt, ElseIfClause, MatchGuard, PipeExpr, RefExpr, DerefExpr, PowerExpr, TryExpr, SuspendExpr, PathExpr, TypeArgsExpr, TrailingCallExpr, PlaceholderExpr, MapExpr, MapEntry, SpreadExpr, ComprehensionExpr, ComprehensionFor, ComprehensionIf, ContextExpr, ContextEntry, Interpolation, LiteralPattern, NamedPattern, DataPattern, DataPatternField, SpreadPattern, RangePattern, DynType, ImplType, RefType, UnionType, ParenType, FunctionType, ProjectionType, ContextType, RestType, InferType, MarkerBound; exempt: Error |
| recheck-precision | modules rechecked, private body edit | 1 | ≤ 1 | PASS |  |
| recheck-precision | modules rechecked, public signature edit | 3 | ≤ 3 | PASS | m004 and its dependents |
| errors-per-run | semantic: 10 mistakes reported once | 10 of 10 | all, once | PASS | 0 reported twice or more; 0 on other lines |
| errors-per-run | mixed: 10 mistakes reported once | 10 of 10 | all, once | PASS | 0 reported twice or more; 0 on other lines |
| diag-location | diagnostics on the mistake's line | 98.5% | ≥ 95.0% | PASS | 66 of 67; misses: operator-line-break@9 |
| fixit-safety | fix-its that add no error | 100.0% | ≥ 100.0% | PASS | 48 of 48 alternatives safe, 48 clean |
| fmt | hd fmt, 10k lines | 19 ms | ≤ 200 ms | PASS |  |
| fmt | second hd fmt changes nothing | no change | idempotent | PASS |  |
| check-cost | checked run time / unchecked run time | 1.93x | ≤ 1.30x | FAIL | median of 7 interleaved paired ratios; checked 183 ms, unchecked 94 ms |
| dev-speed | geomean dev / optimized | 1.22x | ≤ 4.00x | PASS | fib 1.08x (dev minus optimized 0.23 ms/run), sum 1.42x (dev minus optimized 1.37 ms/run), string-build 1.24x (dev minus optimized 0.39 ms/run), map 1.29x (dev minus optimized 0.57 ms/run), sort 1.10x (dev minus optimized 0.23 ms/run) |
| dev-speed | worst case dev / optimized | 1.42x | ≤ 10.00x | PASS | sum |
| proptest-perf | property cases per second | 316k/s | ≥ 100k/s | PASS | 6000 extra cases took 19 ms; hd test, median of 3 |
| proptest-perf | time to shrink a known failure | 7.0 ms | ≤ 1000 ms | PASS | seed 7, minimum price 1000, shrink=500 minus shrink=0, median of 3 |
| unit-test-perf | 1,000 unit tests, warm | 120 ms | ≤ 1000 ms | PASS |  |
| unit-test-perf | overhead per unit test | 111 µs | ≤ 1000 µs | PASS | 0 selected: 7.0 ms, 100 tests: 20 ms |
| integration-test-perf | setup per integration test program | 0.6 ms | ≤ 20 ms | PASS | 0, 2, 10: 8.0, 9.0, 14.0 ms. Fitted startup 7.9 ms. |
| integration-test-perf | cost per doc test | 0.4 ms | ≤ 20 ms | PASS | 0, 2, 10: 7.0, 9.0, 11.0 ms. Fitted startup 7.6 ms. |

## Pillar 2

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| resources | script | - | completes | FAIL | num-hd cold exited 101: error: fft/tests/axes.hd:45:16: ambiguous-type: a type argument has several instantiations through its bound; write it explicitly &#124; error: fft/tests/axes.hd:46:16: ambiguous-type: a type argument has several instantiations through its bound; write it explicitly |
| long-session | RSS growth, REPL inputs 100 to 1000 | - | weekly | N/A | scheduled weekly on Sunday at 00 UTC |
| startup | hd --version: wall time | 1.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: CPU time | 0.5 ms | ≤ 20 ms | PASS | CPU per launch including shell overhead, 20 sequential invocations |
| startup | hd --version: peak RSS | 5.2 MB | ≤ 10.0 MB | PASS | peak resident set including shared pages |
| startup | hd check empty.hd, just written: wall time | 6.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: CPU time | 4.0 ms | ≤ 20 ms | PASS | CPU per launch including shell overhead, 20 sequential invocations |
| startup | hd check empty.hd, just written: peak RSS | 22.0 MB | ≤ 10.0 MB | FAIL | peak resident set including shared pages |
| startup | hd check empty.hd, settled: wall time | 5.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: CPU time | 4.0 ms | ≤ 20 ms | PASS | CPU per launch including shell overhead, 20 sequential invocations |
| startup | hd check empty.hd, settled: peak RSS | 21.9 MB | ≤ 10.0 MB | FAIL | peak resident set including shared pages |
| concurrency | same edits, p95 latency at N = 4 vs N = 1 | 1.79x | ≤ 1.50x | FAIL | same edits, 4 logical CPUs, p95 50 ms vs solo 28 ms, 78/s, CPU/completion 23 ms |
| concurrency | same edits, p95 latency at N = 16 vs N = 1 | 5.21x | ≤ 6.00x | PASS | same edits, 4 logical CPUs, p95 146 ms vs solo 28 ms, 110/s, CPU/completion 21 ms |
| concurrency | distinct edits, p95 latency at N = 4 vs N = 1 | 2.14x | ≤ 1.50x | FAIL | distinct edits, 4 logical CPUs, p95 60 ms vs solo 28 ms, 67/s, CPU/completion 30 ms |
| concurrency | distinct edits, p95 latency at N = 16 vs N = 1 | 7.04x | ≤ 6.00x | FAIL | distinct edits, 4 logical CPUs, p95 197 ms vs solo 28 ms, 81/s, CPU/completion 32 ms |
| disk | artifacts per worktree | 10591 B | ≤ 10.0 MB | PASS | 10 files, shared 10886875 B. Four trees: private 42364 B, shared 11781927 B, shared growth 895052 B |
| disk | toolchain, once per machine | 42.2 MB | recorded, no target | PASS | toolchain files: /home/runner/work/hd-lang/hd-lang/target/dist/hd |
| parallel-speedup | speedup, 50k lines, 4 threads on 2 cores vs 1 | 1.82x | ≥ 1.20x | PASS | by --jobs |
| cache-contention | dependency cache, 8 concurrent fetches: no corruption | intact | no corruption | PASS |  |
| cache-contention | dependency cache, 8 concurrent fetches: fetched once | 360 B | one fetch | PASS | one check 360 pack bytes, 2 connections. Parallel: 2 connections |
| cache-contention | compilation cache, 8 concurrent checks: no corruption | intact | no corruption | PASS |  |
| cache-contention | compilation cache, 8 concurrent checks: modules checked | 9 | one cold check, zero warm | PASS | one cold check: 9.0 modules. Eight warm checks: 0.0. |
| cache-growth | cache size after 100 edits, cap 5 MB | 4.5 MB | ≤ 5.0 MB | PASS | cap set by HD_CACHE_MAX_SIZE |
| io-per-check | source files read, warm check after one edit | 1 | ≤ 1 | PASS | 79 stat'ed; 79 source files; edited src/m039.hd |
| fetch-dedup | connections to the remote, 4 worktrees | 2 | = the first worktree's | PASS | first tree 2 connections, 360 pack bytes. Four trees 360 pack bytes. |

## Pillar 3

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| runtime | script | - | completes | FAIL | build wrote no artifact |
| allocations | guest allocator calls per iteration | unknown | zero in loops, at most one in a chain | N/A | requires checked audit runtime event counters |
| size-startup-heap | tiny program, release Wasm size | 5125 B | ≤ 2048 B | FAIL | benchmarks: fib 5113 B, sum 5026 B, string-build 7701 B, map 9341 B, sort 13068 B |
| size-startup-heap | tiny program, start to first output | 1.0 ms | ≤ 5.0 ms | PASS | release build, run as a native executable |
| size-startup-heap | peak RSS above baseline, map: hd / Node | 0.61x | ≤ 2.00x | PASS | process RSS above empty program: hd 8.7 MB, Node 14.3 MB. Guest heap unavailable. |
| size-startup-heap | peak RSS above baseline, string-build: hd / Node | 0.19x | ≤ 2.00x | PASS | process RSS above empty program: hd 3.8 MB, Node 20.1 MB. Guest heap unavailable. |
| host-call-overhead | Console println, per call | 1.8 µs | ≤ 1.0 µs | FAIL | 100000 calls including I/O, less baseline; release build, run as a native executable |
| host-call-overhead | Fs read_text!, per call | 6.8 µs | ≤ 10 µs | PASS | 10000 calls including I/O, less baseline; release build, run as a native executable |
| host-call-overhead | serde boundary (list_dir!), per call | 14 µs | ≤ 5.0 µs | FAIL | 10000 calls including I/O, less baseline; release build, run as a native executable |
| suspension-overhead | await of a ready value, per await | noise | ≤ 100 ns | N/A | no positive median difference from the empty loop |
| suspension-overhead | all! of two ready tasks, throughput | 50.0M/s | ≥ 1.0M/s | PASS | 40 ns per iteration; release build, run as a native executable |
| suspension-overhead | race! of two ready tasks, throughput | 40.0M/s | ≥ 1.0M/s | PASS | 50 ns per iteration; release build, run as a native executable |
| serde-throughput | JSON encode, hd / Node MB/s | 0.71x | ≥ 0.50x | PASS | 7 paired ratios, p25 0.71x, p75 0.72x; hd 607 MB/s (45488 B document), Node 845 MB/s; HD work 268 ms over 3750 repetitions, Node batches ≥500 ms; release build, run as a native executable |
| serde-throughput | JSON decode, hd / Node MB/s | 1.00x | ≥ 0.50x | PASS | 7 paired ratios, p25 0.97x, p75 1.05x; hd 332 MB/s (45488 B document), Node 332 MB/s; HD work 329 ms over 2520 repetitions, Node batches ≥500 ms; release build, run as a native executable |
| text-throughput | string build, hd / Node MB/s | 7.17x | ≥ 0.50x | PASS | 7 paired ratios, p25 7.10x, p75 7.38x; hd 1932 MB/s (1088890 B document), Node 269 MB/s; HD work 387 ms over 720 repetitions, Node batches ≥500 ms; release build, run as a native executable |
| text-throughput | split, hd / Node MB/s | 3.49x | ≥ 0.50x | PASS | 7 paired ratios, p25 3.45x, p75 3.56x; hd 1912 MB/s (1088890 B document), Node 551 MB/s; HD work 391 ms over 720 repetitions, Node batches ≥500 ms; release build, run as a native executable |
| text-throughput | regex find_all, hd / Node MB/s | 1.68x | ≥ 0.50x | PASS | 7 paired ratios, p25 1.65x, p75 1.69x; hd 307 MB/s (1088890 B document), Node 185 MB/s; HD work 321 ms over 95 repetitions, Node batches ≥500 ms; release build, run as a native executable |
| dead-code | Wasm bytes per 1,000 lines | 8031 B | ≤ 10240 B | PASS | 15183 B at 1075 lines, 87474 B at 10076 lines; release build, run as hd FILE.wasm |
| dead-code | no unused std in the program | none | none | PASS | 914 B either way; checked sizes, and import and export names |
| long-run-memory | RSS growth after warm-up, 10 min | - | ≤ 10.0 MB | N/A | scheduled weekly on Sunday at 00 UTC |

## Correctness gate

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| conformance | node and native pass rate, known failures excluded | unknown | ≥ 100.0% | N/A | Missing or incomplete CI evidence for this commit |
| conformance | checked pass rate, known failures excluded | unknown | ≥ 100.0% | N/A | Missing or incomplete CI evidence for this commit |
| conformance | optimized pass rate, known failures excluded | unknown | ≥ 100.0% | N/A | Missing or incomplete CI evidence for this commit |
| conformance | checked optimized pass rate, known failures excluded | unknown | ≥ 100.0% | N/A | Missing or incomplete CI evidence for this commit |
| conformance | optimized native pass rate, known failures excluded | unknown | ≥ 100.0% | N/A | Missing or incomplete CI evidence for this commit |
| conformance | checked native pass rate, known failures excluded | unknown | ≥ 100.0% | N/A | Missing or incomplete CI evidence for this commit |
| conformance | CLI pass rate, known failures excluded | unknown | ≥ 100.0% | N/A | Missing or incomplete CI evidence for this commit |
| conformance | listed known failures | 0 | ≤ 0 | PASS | KNOWN_FAILURES.tsv |
| incremental-soundness | incremental equals clean, after each edit | 100.0% | ≥ 100.0% | PASS | 20 of 20 runs matched over 16 edits |

## Recent runs

- [2027-01-01T19](daily/2027-01-01T19.json)
- [2027-01-01T05](daily/2027-01-01T05.json)
- [2026-12-31T19](daily/2026-12-31T19.json)
- [2026-12-31T04](daily/2026-12-31T04.json)
- [2026-12-30T19](daily/2026-12-30T19.json)
- [2026-12-30T04](daily/2026-12-30T04.json)
- [2026-12-29T19](daily/2026-12-29T19.json)
- [2026-12-29T05](daily/2026-12-29T05.json)
- [2026-12-28T22](daily/2026-12-28T22.json)
- [2026-12-28T04](daily/2026-12-28T04.json)
- [2026-12-27T18](daily/2026-12-27T18.json)
- [2026-12-27T03](daily/2026-12-27T03.json)
- [2026-12-26T17](daily/2026-12-26T17.json)
- [2026-12-26T04](daily/2026-12-26T04.json)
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
