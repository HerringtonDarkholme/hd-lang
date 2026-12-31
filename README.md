# Daily goal metrics

Finished: 2026-12-31T19:52:54.644Z. Commit: 3ee53133ac6c0d76af2692d4678b32b2597cc537.
Machine: ubuntu-latest, 4 CPUs (Intel(R) Xeon(R) 6975P-C).
Compiler: target/dist/hd.

510 passed, 14 failed, 22 n/a.

Timing movements of 10% or less are flagged as noise, not regressions.

## Changed since the previous run

- edit-latency: p50 check after a body edit: pass 38 ms → pass 26 ms
- edit-latency: p95 check after a body edit: pass 42 ms → pass 30 ms
- edit-latency: p50 check after a signature edit: pass 44 ms → pass 30 ms
- edit-latency: p95 check after a signature edit: pass 48 ms → pass 31 ms
- cold-check: median cold check, 10k lines: pass 278 ms → pass 213 ms
- build-latency: num-hd dev cold: pass 2236 ms → pass 1650 ms
- build-latency: num-hd dev warm: pass 15 ms → pass 9 ms
- build-latency: num-hd dev edit: pass 241 ms → pass 168 ms
- test-latency: median edit-then-test: pass 95 ms → pass 78 ms
- pathological: overlapping-from: time at 4x: pass 65 ms → pass 54 ms
- pathological: deep-blocks: time at 4x: pass 28 ms → pass 17 ms
- pathological: deep-parens: time at 4x: pass 22 ms → pass 16 ms
- pathological: method-chain: time at 4x: pass 34 ms → pass 20 ms
- pathological: iterator-chain: time at 4x: pass 46 ms → pass 29 ms
- pathological: wide-list-literal: time at 4x: pass 80 ms → pass 43 ms
- pathological: large-enum-match: time at 4x: pass 38 ms → pass 22 ms
- pathological: deep-generic: time at 4x: pass 24 ms → pass 18 ms
- pathological: question-chain: time at 4x: pass 37 ms → pass 20 ms
- pathological: big-file: time at 4x: pass 256 ms → pass 134 ms
- scale: list-of-a-doubled-byte build --release: pass 10.92x → pass 9.38x
- fmt: hd fmt, 10k lines: pass 33 ms → pass 17 ms
- startup: hd --version: wall time: pass 3.0 ms → pass 2.0 ms
- startup: hd --version: CPU time: pass 1.5 ms → pass 0.5 ms
- startup: hd check empty.hd, just written: wall time: pass 8.0 ms → pass 5.0 ms
- startup: hd check empty.hd, just written: CPU time: pass 6.5 ms → pass 3.5 ms
- startup: hd check empty.hd, settled: wall time: pass 8.0 ms → pass 4.0 ms
- startup: hd check empty.hd, settled: CPU time: pass 7.0 ms → pass 3.5 ms
- concurrency: same edits, p95 latency at N = 4 vs N = 1: fail 1.63x → fail 2.16x
- concurrency: same edits, p95 latency at N = 16 vs N = 1: pass 4.76x → pass 5.68x
- concurrency: distinct edits, p95 latency at N = 4 vs N = 1: fail 1.78x → fail 2.00x
- proptest-perf: property cases per second: pass 176k/s → pass 240k/s
- proptest-perf: time to shrink a known failure: pass 14 ms → pass 3.0 ms
- unit-test-perf: 1,000 unit tests, warm: pass 215 ms → pass 70 ms
- unit-test-perf: overhead per unit test: pass 206 µs → pass 62 µs
- integration-test-perf: setup per integration test program: pass 0.8 ms → pass 0.3 ms
- integration-test-perf: cost per doc test: pass 0.6 ms → pass 0.5 ms
- runtime: plb2-sudoku: native / rust: pass 1.14x → pass 0.95x
- size-startup-heap: tiny program, start to first output: pass 4.0 ms → pass 2.0 ms
- size-startup-heap: peak RSS above baseline, string-build: hd / Node: pass 0.01x → n/a noise
- host-call-overhead: Console println, per call: fail 2.8 µs → fail 1.0 µs
- host-call-overhead: Fs read_text!, per call: pass 8.9 µs → pass 2.9 µs
- host-call-overhead: serde boundary (list_dir!), per call: fail 18 µs → fail 6.5 µs
- suspension-overhead: all! of two ready tasks, throughput: pass 25.0M/s → pass 44.4M/s
- suspension-overhead: race! of two ready tasks, throughput: pass 20.0M/s → pass 30.8M/s
- serde-throughput: JSON encode, hd / Node MB/s: pass 0.63x → pass 0.56x
- text-throughput: split, hd / Node MB/s: pass 3.03x → pass 3.43x

## Pillar 1

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| edit-latency | p50 check after a body edit | 26 ms | ≤ 50 ms | PASS | body edits in order (ms): 26, 26, 26, 30, 25, 28, 26, 30, 28, 27, 28, 27, 25, 25, 26, 25, 28, 28, 29, 25 |
| edit-latency | p95 check after a body edit | 30 ms | ≤ 200 ms | PASS | body edits in order (ms): 26, 26, 26, 30, 25, 28, 26, 30, 28, 27, 28, 27, 25, 25, 26, 25, 28, 28, 29, 25 |
| edit-latency | p50 check after a signature edit | 30 ms | ≤ 50 ms | PASS | signature edits in order (ms): 30, 31, 31, 30, 31, 27, 29, 29, 27, 30, 31, 29, 29, 30, 28, 31, 30, 31, 27, 28 |
| edit-latency | p95 check after a signature edit | 31 ms | ≤ 200 ms | PASS | signature edits in order (ms): 30, 31, 31, 30, 31, 27, 29, 29, 27, 30, 31, 29, 29, 30, 28, 31, 30, 31, 27, 28 |
| cold-check | median cold check, 10k lines | 213 ms | ≤ 1000 ms | PASS |  |
| build-latency | num-hd dev cold | 1650 ms | successful completion | PASS | bench executable, two workers, wall time |
| build-latency | num-hd dev warm | 9 ms | successful completion | PASS | bench executable, two workers, wall time |
| build-latency | num-hd dev edit | 168 ms | successful completion | PASS | bench executable, two workers, wall time |
| test-latency | median edit-then-test | 78 ms | ≤ 300 ms | PASS |  |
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
| pathological | overlapping-from: time at 4x | 54 ms | ≤ 2000 ms | PASS |  |
| pathological | overlapping-from: peak RSS at 4x | 76.2 MB | ≤ 200.0 MB | PASS |  |
| pathological | overlapping-from: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 30.0 → 54.0 ms, start-up 17.0 ms |
| pathological | deep-blocks: time at 4x | 17 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-blocks: peak RSS at 4x | 59.8 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-blocks: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 18.0 → 17.0 ms, start-up 17.0 ms |
| pathological | deep-parens: time at 4x | 16 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-parens: peak RSS at 4x | 61.3 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-parens: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 15.0 → 16.0 ms, start-up 17.0 ms |
| pathological | method-chain: time at 4x | 20 ms | ≤ 2000 ms | PASS |  |
| pathological | method-chain: peak RSS at 4x | 64.7 MB | ≤ 200.0 MB | PASS |  |
| pathological | method-chain: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 19.0 → 20.0 ms, start-up 17.0 ms |
| pathological | iterator-chain: time at 4x | 29 ms | ≤ 2000 ms | PASS |  |
| pathological | iterator-chain: peak RSS at 4x | 64.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | iterator-chain: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 23.0 → 29.0 ms, start-up 17.0 ms |
| pathological | wide-list-literal: time at 4x | 43 ms | ≤ 2000 ms | PASS |  |
| pathological | wide-list-literal: peak RSS at 4x | 88.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | wide-list-literal: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 29.0 → 43.0 ms, start-up 17.0 ms |
| pathological | large-enum-match: time at 4x | 22 ms | ≤ 2000 ms | PASS |  |
| pathological | large-enum-match: peak RSS at 4x | 65.3 MB | ≤ 200.0 MB | PASS |  |
| pathological | large-enum-match: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 20.0 → 22.0 ms, start-up 17.0 ms |
| pathological | deep-generic: time at 4x | 18 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-generic: peak RSS at 4x | 61.8 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-generic: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 18.0 → 18.0 ms, start-up 17.0 ms |
| pathological | question-chain: time at 4x | 20 ms | ≤ 2000 ms | PASS |  |
| pathological | question-chain: peak RSS at 4x | 64.4 MB | ≤ 200.0 MB | PASS |  |
| pathological | question-chain: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 19.0 → 20.0 ms, start-up 17.0 ms |
| pathological | big-file: time at 4x | 134 ms | ≤ 2000 ms | PASS |  |
| pathological | big-file: peak RSS at 4x | 121.7 MB | ≤ 200.0 MB | PASS |  |
| pathological | big-file: growth exponent | 0.96 | ≤ 1.30 | PASS | 2x→4x; 77.0 → 134.0 ms, start-up 17.0 ms |
| scale | fn-items check | 4.03x | ≤ 5x | PASS | stage_copied_bytes 422170 → 1702559 (4.03x, limit 5.00x) |
| scale | fn-items fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | fn-items build | 4.02x | ≤ 5x | PASS | stage_copied_bytes 4130658 → 16601070 (4.02x, limit 5.00x) |
| scale | bang-chain check | 4.02x | ≤ 5x | PASS | stage_copied_bytes 409814 → 1647277 (4.02x, limit 5.00x) |
| scale | bang-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | bang-chain build | 4.01x | ≤ 5x | PASS | stage_calls 498 → 1998 (4.01x, limit 5.00x) |
| scale | struct-items check | 4.13x | ≤ 5x | PASS | stage_fuel 165359442 → 683527760 (4.13x, limit 5.00x) |
| scale | struct-items fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | struct-items build | 4.16x | ≤ 5x | PASS | stage_fuel 682265641 → 2837757028 (4.16x, limit 5.00x) |
| scale | enum-items check | 4.07x | ≤ 5x | PASS | stage_copied_bytes 870225 → 3545724 (4.07x, limit 5.00x) |
| scale | enum-items fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | enum-items build | 4.08x | ≤ 5x | PASS | stage_copied_bytes 7022280 → 28669718 (4.08x, limit 5.00x) |
| scale | trait-items check | 4.05x | ≤ 5x | PASS | stage_fuel 674727155 → 2730026284 (4.05x, limit 5.00x) |
| scale | trait-items fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | trait-items build | 4.06x | ≤ 5x | PASS | stage_fuel 2418255123 → 9825334460 (4.06x, limit 5.00x) |
| scale | impl-methods check | 4.03x | ≤ 5x | PASS | stage_copied_bytes 530903 → 2140533 (4.03x, limit 5.00x) |
| scale | impl-methods fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | impl-methods build | 4.12x | ≤ 5x | PASS | stage_copied_bytes 4856616 → 20006266 (4.12x, limit 5.00x) |
| scale | traits-of-one-struct check | 4.06x | ≤ 5x | PASS | stage_fuel 491298698 → 1994302520 (4.06x, limit 5.00x) |
| scale | traits-of-one-struct fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | traits-of-one-struct build | 4.07x | ≤ 5x | PASS | stage_fuel 1876793298 → 7640804922 (4.07x, limit 5.00x) |
| scale | impls-of-one-trait check | 4.01x | ≤ 5x | PASS | stage_copied_bytes 1118864 → 4491948 (4.01x, limit 5.00x) |
| scale | impls-of-one-trait fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | impls-of-one-trait build | 4.07x | ≤ 5x | PASS | stage_copied_bytes 10424612 → 42444984 (4.07x, limit 5.00x) |
| scale | operator-impls check | 4.04x | ≤ 5x | PASS | stage_copied_bytes 1267716 → 5120890 (4.04x, limit 5.00x) |
| scale | operator-impls fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | operator-impls build | 4.03x | ≤ 5x | PASS | stage_copied_bytes 7737878 → 31179689 (4.03x, limit 5.00x) |
| scale | derive-items check | 4.00x | ≤ 5x | PASS | stage_bodies 1750 → 7000 (4.00x, limit 5.00x) |
| scale | derive-items fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | derive-items build | 4.00x | ≤ 5x | PASS | stage_bodies 1750 → 7000 (4.00x, limit 5.00x) |
| scale | dyn-values check | 4.04x | ≤ 5x | PASS | stage_fuel 595142556 → 2402834355 (4.04x, limit 5.00x) |
| scale | dyn-values fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | dyn-values build | 4.15x | ≤ 5x | PASS | stage_copied_bytes 9327095 → 38666877 (4.15x, limit 5.00x) |
| scale | consts check | 4.08x | ≤ 5x | PASS | stage_copied_bytes 135004 → 550483 (4.08x, limit 5.00x) |
| scale | consts fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | consts build | 4.12x | ≤ 5x | PASS | stage_fuel 317762153 → 1308029416 (4.12x, limit 5.00x) |
| scale | local-items check | 4.04x | ≤ 5x | PASS | stage_copied_bytes 707931 → 2861795 (4.04x, limit 5.00x) |
| scale | local-items fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | local-items build | 4.21x | ≤ 5x | PASS | stage_copied_bytes 6732012 → 28363285 (4.21x, limit 5.00x) |
| scale | syntax-items check | 4.00x | ≤ 5x | PASS | stage_bodies 2601 → 10401 (4.00x, limit 5.00x) |
| scale | syntax-items fmt | 3.99x | ≤ 10x | PASS | alloc_bytes 644296 → 2570296 (3.99x, limit 10.00x) |
| scale | syntax-items build | 4.00x | ≤ 5x | PASS | stage_copied_bytes 36260585 → 145090473 (4.00x, limit 5.00x) |
| scale | struct-chain check | 4.10x | ≤ 5x | PASS | stage_fuel 101386834 → 415295608 (4.10x, limit 5.00x) |
| scale | struct-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | struct-chain-values check | 4.03x | ≤ 5x | PASS | stage_fuel 106968196 → 430820290 (4.03x, limit 5.00x) |
| scale | struct-chain-values fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | struct-chain-values build | 4.02x | ≤ 5x | PASS | stage_copies 5472 → 21972 (4.02x, limit 5.00x) |
| scale | modules check | 4.00x | ≤ 5x | PASS | stage_copied_bytes 1755971 → 7031378 (4.00x, limit 5.00x) |
| scale | modules fmt | 4.00x | ≤ 5x | PASS | allocs 22497 → 90001 (4.00x, limit 5.00x) |
| scale | modules build | 4.06x | ≤ 5x | PASS | hashes 12352 → 50104 (4.06x, limit 5.00x) |
| scale | use-names check | 4.04x | ≤ 5x | PASS | stage_fuel 271871173 → 1099194037 (4.04x, limit 5.00x) |
| scale | use-names fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | use-names build | 4.04x | ≤ 5x | PASS | stage_fuel 1179724320 → 4760568863 (4.04x, limit 5.00x) |
| scale | generic-fns check | 4.03x | ≤ 5x | PASS | stage_copied_bytes 545920 → 2202648 (4.03x, limit 5.00x) |
| scale | generic-fns fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-fns build | 4.02x | ≤ 5x | PASS | stage_fuel 2214770357 → 8902304730 (4.02x, limit 5.00x) |
| scale | generic-params check | 4.00x | ≤ 5x | PASS | lexed_bytes 1800 → 7200 (4.00x, limit 5.00x) |
| scale | generic-params fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-params build | 4.00x | ≤ 5x | PASS | lexed_bytes 1800 → 7200 (4.00x, limit 5.00x) |
| scale | param-bounds check | 4.43x | ≤ 5x | PASS | stage_fuel 43172491 → 191240621 (4.43x, limit 5.00x) |
| scale | param-bounds fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | param-bounds build | 4.31x | ≤ 5x | PASS | stage_fuel 61946262 → 266842585 (4.31x, limit 5.00x) |
| scale | type-defaults check | 4.04x | ≤ 5x | PASS | stage_copied_bytes 1554008 → 6272616 (4.04x, limit 5.00x) |
| scale | type-defaults fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | type-defaults build | 4.09x | ≤ 5x | PASS | stage_copied_bytes 9882802 → 40426030 (4.09x, limit 5.00x) |
| scale | alias-chain check | 9.42x | ≤ 5x | PASS | accepted superlinear, types.limit.type-size: stage_fuel 162302144 → 1528424633 (9.42x, limit 5.00x) |
| scale | alias-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | alias-chain build | 8.68x | ≤ 5x | PASS | accepted superlinear, types.limit.type-size: stage_fuel 187801483 → 1630958869 (8.68x, limit 5.00x) |
| scale | row-chain check | 4.10x | ≤ 5x | PASS | stage_fuel 239416729 → 981254044 (4.10x, limit 5.00x) |
| scale | row-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | row-chain build | 4.11x | ≤ 5x | PASS | stage_copied_bytes 5557367 → 22820839 (4.11x, limit 5.00x) |
| scale | row-traits check | 4.14x | ≤ 5x | PASS | stage_fuel 59279206 → 245290256 (4.14x, limit 5.00x) |
| scale | row-traits fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | row-traits build | 4.12x | ≤ 5x | PASS | stage_fuel 78611423 → 323639463 (4.12x, limit 5.00x) |
| scale | closures check | 4.28x | ≤ 5x | PASS | stage_copied_bytes 149522 → 640426 (4.28x, limit 5.00x) |
| scale | closures fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | closures build | 4.48x | ≤ 5x | PASS | stage_copied_bytes 1868729 → 8374449 (4.48x, limit 5.00x) |
| scale | generic-local-fns check | 4.16x | ≤ 5x | PASS | stage_copied_bytes 259684 → 1080442 (4.16x, limit 5.00x) |
| scale | generic-local-fns fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-local-fns build | 4.26x | ≤ 5x | PASS | stage_copied_bytes 4536272 → 19307064 (4.26x, limit 5.00x) |
| scale | let-statements check | 4.27x | ≤ 5x | PASS | stage_copied_bytes 93076 → 397573 (4.27x, limit 5.00x) |
| scale | let-statements fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | let-statements build | 4.47x | ≤ 5x | PASS | stage_fuel 243751541 → 1088629551 (4.47x, limit 5.00x) |
| scale | matches check | 4.32x | ≤ 5x | PASS | stage_copied_bytes 289592 → 1252171 (4.32x, limit 5.00x) |
| scale | matches fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | matches build | 4.38x | ≤ 5x | PASS | stage_copied_bytes 1174258 → 5140894 (4.38x, limit 5.00x) |
| scale | enum-arms check | 4.25x | ≤ 5x | PASS | stage_copied_bytes 125142 → 532157 (4.25x, limit 5.00x) |
| scale | enum-arms fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | enum-arms build | 4.23x | ≤ 5x | PASS | stage_copied_bytes 613016 → 2594950 (4.23x, limit 5.00x) |
| scale | tuple-patterns check | 4.43x | ≤ 5x | PASS | stage_copied_bytes 156242 → 692295 (4.43x, limit 5.00x) |
| scale | tuple-patterns fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | tuple-patterns build | 4.48x | ≤ 5x | PASS | stage_copied_bytes 598837 → 2683291 (4.48x, limit 5.00x) |
| scale | range-patterns check | 4.05x | ≤ 5x | PASS | stage_copied_bytes 681383 → 2760951 (4.05x, limit 5.00x) |
| scale | range-patterns fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | range-patterns build | 4.10x | ≤ 5x | PASS | stage_copied_bytes 5035445 → 20645688 (4.10x, limit 5.00x) |
| scale | wide-struct check | 4.14x | ≤ 5x | PASS | stage_copied_bytes 92449 → 382503 (4.14x, limit 5.00x) |
| scale | wide-struct fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | wide-struct build | 4.18x | ≤ 5x | PASS | stage_copied_bytes 457649 → 1914528 (4.18x, limit 5.00x) |
| scale | call-args check | 4.12x | ≤ 5x | PASS | stage_copied_bytes 5294 → 21790 (4.12x, limit 5.00x) |
| scale | call-args fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | call-args build | 4.00x | ≤ 5x | PASS | lexed_bytes 400 → 1600 (4.00x, limit 5.00x) |
| scale | binary-chain check | 4.13x | ≤ 5x | PASS | stage_copied_bytes 15813 → 65313 (4.13x, limit 5.00x) |
| scale | binary-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | binary-chain build | 4.15x | ≤ 5x | PASS | stage_fuel 53854105 → 223250780 (4.15x, limit 5.00x) |
| scale | interpolation check | 4.34x | ≤ 5x | PASS | stage_copied_bytes 84279 → 365569 (4.34x, limit 5.00x) |
| scale | interpolation fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | interpolation build | 4.62x | ≤ 5x | PASS | stage_fuel 503706245 → 2325498540 (4.62x, limit 5.00x) |
| scale | list-literal check | 4.13x | ≤ 5x | PASS | stage_copied_bytes 37877 → 156305 (4.13x, limit 5.00x) |
| scale | list-literal fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | list-literal build | 4.10x | ≤ 5x | PASS | stage_copied_bytes 241329 → 989219 (4.10x, limit 5.00x) |
| scale | method-chain check | 4.18x | ≤ 5x | PASS | stage_copied_bytes 23374 → 97691 (4.18x, limit 5.00x) |
| scale | method-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | method-chain build | 4.00x | ≤ 5x | PASS | lexed_bytes 8000 → 32000 (4.00x, limit 5.00x) |
| scale | pipe-chain check | 4.25x | ≤ 5x | PASS | stage_copied_bytes 13169 → 55983 (4.25x, limit 5.00x) |
| scale | pipe-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | pipe-chain build | 4.00x | ≤ 5x | PASS | lexed_bytes 3500 → 14000 (4.00x, limit 5.00x) |
| scale | question-chain check | 4.50x | ≤ 5x | PASS | stage_copied_bytes 75066 → 338079 (4.50x, limit 5.00x) |
| scale | question-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | question-chain build | 4.31x | ≤ 5x | PASS | stage_copied_bytes 424559 → 1829196 (4.31x, limit 5.00x) |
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
| scale | option-nest build | 4.36x | ≤ 5x | PASS | stage_copied_bytes 8067 → 35205 (4.36x, limit 5.00x) |
| scale | list-type-nest check | 4.11x | ≤ 5x | PASS | stage_copied_bytes 2354 → 9668 (4.11x, limit 5.00x) |
| scale | list-type-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | list-type-nest build | 4.06x | ≤ 5x | PASS | stage_fuel 320995551 → 1302242827 (4.06x, limit 5.00x) |
| scale | generic-nest check | 3.99x | ≤ 5x | PASS | stage_fuel 1040809 → 4153826 (3.99x, limit 5.00x) |
| scale | generic-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-nest build | 4.10x | ≤ 5x | PASS | stage_copied_bytes 44747 → 183479 (4.10x, limit 5.00x) |
| scale | paren-nest check | 4.01x | ≤ 5x | PASS | stage_copied_bytes 496 → 1989 (4.01x, limit 5.00x) |
| scale | paren-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | paren-nest build | 4.65x | ≤ 5x | PASS | stage_fuel 1452364 → 6749131 (4.65x, limit 5.00x) |
| scale | arith-nest check | 4.42x | ≤ 5x | PASS | stage_copied_bytes 1352 → 5976 (4.42x, limit 5.00x) |
| scale | arith-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | arith-nest build | 4.29x | ≤ 5x | PASS | stage_copied_bytes 9231 → 39596 (4.29x, limit 5.00x) |
| scale | bool-nest check | 4.38x | ≤ 5x | PASS | stage_copied_bytes 1024 → 4490 (4.38x, limit 5.00x) |
| scale | bool-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | bool-nest build | 4.43x | ≤ 5x | PASS | stage_copied_bytes 4404 → 19488 (4.43x, limit 5.00x) |
| scale | bit-nest check | 4.45x | ≤ 5x | PASS | stage_copied_bytes 2699 → 12019 (4.45x, limit 5.00x) |
| scale | bit-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | bit-nest build | 4.51x | ≤ 5x | PASS | stage_copied_bytes 10715 → 48361 (4.51x, limit 5.00x) |
| scale | tuple-nest check | 4.22x | ≤ 5x | PASS | stage_copied_bytes 1995 → 8426 (4.22x, limit 5.00x) |
| scale | tuple-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | tuple-nest build | 4.32x | ≤ 5x | PASS | stage_copied_bytes 10284 → 44466 (4.32x, limit 5.00x) |
| scale | tuple-nest-string check | 4.22x | ≤ 5x | PASS | stage_copied_bytes 2032 → 8583 (4.22x, limit 5.00x) |
| scale | tuple-nest-string fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | tuple-nest-string build | 4.20x | ≤ 5x | PASS | stage_fuel 22282111 → 93478717 (4.20x, limit 5.00x) |
| scale | if-expr-nest check | 4.10x | ≤ 5x | PASS | stage_copied_bytes 773 → 3171 (4.10x, limit 5.00x) |
| scale | if-expr-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | if-expr-nest build | 4.16x | ≤ 5x | PASS | stage_fuel 2402345 → 10004152 (4.16x, limit 5.00x) |
| scale | call-nest check | 3.65x | ≤ 5x | PASS | stage_fuel 716014 → 2613389 (3.65x, limit 5.00x) |
| scale | call-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | call-nest build | 2.70x | ≤ 5x | PASS | stage_fuel 4314201 → 11664363 (2.70x, limit 5.00x) |
| scale | index-nest check | 4.20x | ≤ 5x | PASS | stage_copied_bytes 1570 → 6593 (4.20x, limit 5.00x) |
| scale | index-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | index-nest build | 4.14x | ≤ 5x | PASS | stage_copied_bytes 11903 → 49233 (4.14x, limit 5.00x) |
| scale | fn-nest check | 10.74x | ≤ 13.42x | PASS | lexed_bytes 1824 → 19584 (10.74x, limit 13.42x) |
| scale | fn-nest fmt | - | ≤ 13.42x | PASS | no counter reached the floor |
| scale | fn-nest build | 10.74x | ≤ 13.42x | PASS | lexed_bytes 1824 → 19584 (10.74x, limit 13.42x) |
| scale | module-path-nest check | 11.49x | ≤ 14.36x | PASS | lexed_bytes 1231 → 14143 (11.49x, limit 14.36x) |
| scale | module-path-nest fmt | 9.87x | ≤ 28.72x | PASS | alloc_bytes 107587 → 1061765 (9.87x, limit 28.72x) |
| scale | module-path-nest build | 11.49x | ≤ 14.36x | PASS | lexed_bytes 1231 → 14143 (11.49x, limit 14.36x) |
| scale | nested-functions-with-a-row check | 11.66x | ≤ 14.57x | PASS | lexed_bytes 387 → 4512 (11.66x, limit 14.57x) |
| scale | nested-generic-functions check | 11.09x | ≤ 13.86x | PASS | lexed_bytes 540 → 5989 (11.09x, limit 13.86x) |
| scale | wide-functions-with-a-row check | 4.28x | ≤ 5.2x | PASS | stage_copied_bytes 45071 → 192700 (4.28x, limit 5.20x) |
| scale | ring-of-function-values check | 4.19x | ≤ 5.18x | PASS | stage_fuel 62742020 → 262859333 (4.19x, limit 5.18x) |
| scale | omitted-results check | 4.12x | ≤ 5.15x | PASS | lexed_bytes 6488 → 26740 (4.12x, limit 5.15x) |
| scale | omitted-results-from-main check | 4.13x | ≤ 5.15x | PASS | stage_fuel 95958057 → 396347571 (4.13x, limit 5.15x) |
| scale | omitted-results-reading-a-binding check | 4.12x | ≤ 5.15x | PASS | lexed_bytes 6488 → 26740 (4.12x, limit 5.15x) |
| scale | omitted-results-in-a-cycle check | 4.15x | ≤ 5.15x | PASS | stage_fuel 77076927 → 319884908 (4.15x, limit 5.15x) |
| scale | omitted-results-reading-a-later-binding check | 4.13x | ≤ 5.15x | PASS | stage_fuel 95490211 → 394526719 (4.13x, limit 5.15x) |
| scale | omitted-results-naming-a-later-binding check | 4.12x | ≤ 5.15x | PASS | lexed_bytes 6488 → 26740 (4.12x, limit 5.15x) |
| scale | inferred-results-and-rows check | 4.35x | ≤ 5.43x | PASS | lexed_bytes 2242 → 9742 (4.35x, limit 5.43x) |
| scale | rows-in-a-ring check | 4.07x | ≤ 5.08x | PASS | lexed_bytes 14668 → 59668 (4.07x, limit 5.08x) |
| scale | rows-through-a-hub check | 4.08x | ≤ 5.07x | PASS | stage_copied_bytes 264255 → 1079236 (4.08x, limit 5.07x) |
| scale | rows-in-a-call-cycle check | 4.23x | ≤ 5.19x | PASS | stage_fuel 46717028 → 197513678 (4.23x, limit 5.19x) |
| scale | rows-in-a-wide-call-cycle check | 4.26x | ≤ 5.32x | PASS | lexed_bytes 34720 → 147820 (4.26x, limit 5.32x) |
| scale | rows-callee-first check | 4.23x | ≤ 5.19x | PASS | stage_fuel 46653617 → 197263022 (4.23x, limit 5.19x) |
| scale | rows-callee-first-wide check | 4.21x | ≤ 5.26x | PASS | lexed_bytes 35224 → 148324 (4.21x, limit 5.26x) |
| scale | same-named-methods check | 4.07x | ≤ 5.05x | PASS | stage_fuel 318702160 → 1296858937 (4.07x, limit 5.05x) |
| scale | generic-aliases check | 5.18x | ≤ 5.54x | PASS | stage_fuel 9023463 → 46759275 (5.18x, limit 5.54x) |
| scale | generic-aliases-unmet check | 5.50x | ≤ 5.54x | PASS | stage_fuel 9704008 → 53383809 (5.50x, limit 5.54x) |
| scale | generic-aliases-of-a-type check | 5.06x | ≤ 5.54x | PASS | stage_fuel 10020813 → 50727931 (5.06x, limit 5.54x) |
| scale | aliases-past-the-depth check | 4.41x | ≤ 5.32x | PASS | allocs 56419 → 248581 (4.41x, limit 5.32x) |
| scale | public-aliases-past-the-depth check | 4.41x | ≤ 5.28x | PASS | allocs 56399 → 248581 (4.41x, limit 5.28x) |
| scale | chain-of-structs check | 4.20x | ≤ 5.25x | PASS | lexed_bytes 14228 → 59727 (4.20x, limit 5.25x) |
| scale | chain-of-generic-structs check | 4.09x | ≤ 5.11x | PASS | lexed_bytes 19166 → 78416 (4.09x, limit 5.11x) |
| scale | users-of-a-growing-struct check | 4.28x | ≤ 5.35x | PASS | stage_copied_bytes 7228 → 30928 (4.28x, limit 5.35x) |
| scale | calls-on-a-growing-struct check | 4.11x | ≤ 5.12x | PASS | stage_copied_bytes 42288 → 173688 (4.11x, limit 5.12x) |
| scale | ring-of-growing-structs check | 4.24x | ≤ 5.3x | PASS | lexed_bytes 5562 → 23562 (4.24x, limit 5.30x) |
| scale | ring-of-structs check | 4.24x | ≤ 5.18x | PASS | stage_fuel 33548040 → 142205998 (4.24x, limit 5.18x) |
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
| scale | nest-of-generic-calls check | 5.27x | ≤ 6.5x | PASS | stage_copied_bytes 290 → 1528 (5.27x, limit 6.50x) |
| scale | nest-of-a-parameter check | 5.26x | ≤ 6.5x | PASS | stage_fuel 745605 → 3923627 (5.26x, limit 6.50x) |
| scale | nest-of-nine-parameters check | 5.20x | ≤ 6.5x | PASS | stage_copied_bytes 1129 → 5875 (5.20x, limit 6.50x) |
| scale | aliases-that-do-not-copy check | 7.35x | ≤ 5.59x | PASS | known superlinear, #3384: stage_copied_bytes 23436 → 172325 (7.35x, limit 5.59x) |
| scale | variants-with-shared-data check | 4.26x | ≤ 5.32x | PASS | lexed_bytes 10744 → 45744 (4.26x, limit 5.32x) |
| scale | self-recursive-bounds check | 4.35x | ≤ 5.43x | PASS | lexed_bytes 568 → 2468 (4.35x, limit 5.43x) |
| scale | wide-local-headers check | 4.38x | ≤ 5.48x | PASS | lexed_bytes 1464 → 6414 (4.38x, limit 5.48x) |
| scale | nested-local-headers check | 9.92x | ≤ 12.4x | PASS | lexed_bytes 288 → 2858 (9.92x, limit 12.40x) |
| scale | wide-header-outlives check | 4.21x | ≤ 5.21x | PASS | stage_fuel 22330817 → 94000422 (4.21x, limit 5.21x) |
| scale | deep-header-outlives check | 6.03x | ≤ 7.5x | PASS | stage_fuel 1341840 → 8091433 (6.03x, limit 7.50x) |
| scale | marker-of-growing-enums check | 4.44x | ≤ 5.38x | PASS | stage_fuel 593850483 → 2635664029 (4.44x, limit 5.38x) |
| scale | marker-that-enums-lack check | 4.44x | ≤ 5.38x | PASS | stage_fuel 597492247 → 2650769974 (4.44x, limit 5.38x) |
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
| scale | deep-const-inference check | 6.67x | ≤ 8.15x | PASS | stage_fuel 1266122 → 8446470 (6.67x, limit 8.15x) |
| scale | const-inference-of-a-local-function check | 4.14x | ≤ 5.03x | PASS | stage_copied_bytes 17114 → 70837 (4.14x, limit 5.03x) |
| scale | const-inference-across-bodies check | 4.04x | ≤ 5.06x | PASS | lexed_bytes 15766 → 63766 (4.04x, limit 5.06x) |
| scale | prefix-operators check | 4.19x | ≤ 5.01x | PASS | stage_copied_bytes 10376 → 43465 (4.19x, limit 5.01x) |
| scale | joined-list check | 4.47x | ≤ 5.59x | PASS | lexed_bytes 2882 → 12882 (4.47x, limit 5.59x) |
| scale | newtype-constructors check | 4.11x | ≤ 5.12x | PASS | stage_copied_bytes 101270 → 415996 (4.11x, limit 5.12x) |
| scale | nested-newtype-constructors check | 6.21x | ≤ 7.5x | PASS | stage_copied_bytes 33647 → 208808 (6.21x, limit 7.50x) |
| scale | function-arguments-across-bodies check | 4.15x | ≤ 5.15x | PASS | stage_fuel 95864813 → 397471294 (4.15x, limit 5.15x) |
| scale | function-arguments-nested check | 6.35x | ≤ 7.5x | PASS | stage_copied_bytes 381 → 2421 (6.35x, limit 7.50x) |
| scale | calls-that-know-their-caller check | 4.26x | ≤ 5.01x | PASS | stage_copied_bytes 166668 → 709289 (4.26x, limit 5.01x) |
| scale | small-functions check | 4.03x | ≤ 5.03x | PASS | stage_copied_bytes 260691 → 1050633 (4.03x, limit 5.03x) |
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
| scale | local-traits-of-one-method check | 4.16x | ≤ 5.15x | PASS | stage_fuel 159381924 → 662897246 (4.16x, limit 5.15x) |
| scale | bounded-traits-of-one-method check | 4.20x | ≤ 5.24x | PASS | lexed_bytes 36336 → 152436 (4.20x, limit 5.24x) |
| scale | inherent-members-of-one-name check | 4.08x | ≤ 5.05x | PASS | stage_fuel 245446481 → 1000381941 (4.08x, limit 5.05x) |
| scale | same-name-traits check | 4.20x | ≤ 5.25x | PASS | lexed_bytes 21292 → 89392 (4.20x, limit 5.25x) |
| scale | calls-of-one-trait check | 4.18x | ≤ 5.23x | PASS | lexed_bytes 10748 → 44948 (4.18x, limit 5.23x) |
| scale | calls-beside-a-blanket check | 4.18x | ≤ 5.23x | PASS | lexed_bytes 10748 → 44948 (4.18x, limit 5.23x) |
| scale | struct-of-many-traits check | 4.23x | ≤ 5.28x | PASS | lexed_bytes 11712 → 49512 (4.23x, limit 5.28x) |
| scale | bound-dispatch check | 4.06x | ≤ 5.08x | PASS | lexed_bytes 18994 → 77194 (4.06x, limit 5.08x) |
| scale | trait-value-dispatch check | 4.07x | ≤ 5.09x | PASS | lexed_bytes 23244 → 94644 (4.07x, limit 5.09x) |
| scale | nested-method-choice check | 5.02x | ≤ 5.94x | PASS | stage_copied_bytes 887 → 4451 (5.02x, limit 5.94x) |
| scale | instance-per-argument check | 4.78x | ≤ 5.22x | PASS | stage_fuel 124539712 → 595295334 (4.78x, limit 5.22x) |
| scale | method-calls-through-bounds check | 4.52x | ≤ 5.34x | PASS | stage_fuel 42020642 → 190056516 (4.52x, limit 5.34x) |
| scale | associated-calls-through-bounds check | 4.32x | ≤ 5.36x | PASS | stage_fuel 34789696 → 150234776 (4.32x, limit 5.36x) |
| scale | row-of-traits-reversed check | 4.24x | ≤ 5.3x | PASS | lexed_bytes 7220 → 30620 (4.24x, limit 5.30x) |
| scale | failing-calls-of-shared-traits check | 4.32x | ≤ 5.24x | PASS | allocs 394 → 1701 (4.32x, limit 5.24x) |
| scale | failing-calls-of-own-traits check | 4.32x | ≤ 5.27x | PASS | allocs 394 → 1701 (4.32x, limit 5.27x) |
| scale | opaque-results check | 4.54x | ≤ 5.68x | PASS | lexed_bytes 244 → 1108 (4.54x, limit 5.68x) |
| scale | supplied-requirements check | 4.25x | ≤ 5.08x | PASS | stage_copied_bytes 19574 → 83231 (4.25x, limit 5.08x) |
| scale | supplied-requirements-under-providers check | 6.17x | ≤ 7.71x | PASS | lexed_bytes 3156 → 19476 (6.17x, limit 7.71x) |
| scale | supplied-requirements-across-bodies check | 4.95x | ≤ 5.23x | PASS | stage_fuel 101047231 → 500630621 (4.95x, limit 5.23x) |
| scale | competing-scopes check | 4.27x | ≤ 5.15x | PASS | stage_copied_bytes 62006 → 264955 (4.27x, limit 5.15x) |
| scale | constrained-competing-scopes check | 4.41x | ≤ 5.15x | PASS | stage_copied_bytes 121909 → 537084 (4.41x, limit 5.15x) |
| scale | wide-outlives check | 4.50x | ≤ 5.2x | PASS | stage_fuel 71422008 → 321283220 (4.50x, limit 5.20x) |
| scale | deep-outlives check | 6.56x | ≤ 8.21x | PASS | lexed_bytes 234 → 1536 (6.56x, limit 8.21x) |
| scale | wide-outlives-with-constants check | 4.42x | ≤ 5.18x | PASS | stage_fuel 82280863 → 363936124 (4.42x, limit 5.18x) |
| scale | deep-outlives-with-constants check | 6.44x | ≤ 8.04x | PASS | lexed_bytes 303 → 1950 (6.44x, limit 8.04x) |
| scale | wide-outlives-by-head check | 4.82x | ≤ 5.21x | PASS | stage_fuel 74867158 → 360962866 (4.82x, limit 5.21x) |
| scale | deep-outlives-by-head check | 6.56x | ≤ 8.21x | PASS | lexed_bytes 234 → 1536 (6.56x, limit 8.21x) |
| scale | wide-outlives-by-argument check | 5.13x | ≤ 5.19x | PASS | stage_fuel 75088287 → 385393117 (5.13x, limit 5.19x) |
| scale | deep-outlives-by-argument check | 6.87x | ≤ 7.5x | PASS | stage_fuel 2848556 → 19566817 (6.87x, limit 7.50x) |
| scale | conversions-with-outlives check | 4.27x | ≤ 5.2x | PASS | stage_copied_bytes 14342 → 61310 (4.27x, limit 5.20x) |
| scale | conversions-with-deep-outlives check | 6.14x | ≤ 7.68x | PASS | lexed_bytes 234 → 1437 (6.14x, limit 7.68x) |
| scale | copies-that-close check | 4.21x | ≤ 5.26x | PASS | lexed_bytes 2246 → 9446 (4.21x, limit 5.26x) |
| scale | copies-that-do-not-close check | 4.30x | ≤ 5.26x | PASS | stage_copied_bytes 7401 → 31844 (4.30x, limit 5.26x) |
| scale | element-loans check | 4.21x | ≤ 5.26x | PASS | lexed_bytes 4394 → 18494 (4.21x, limit 5.26x) |
| scale | element-pushes check | 4.20x | ≤ 5.08x | PASS | stage_copied_bytes 21322 → 89593 (4.20x, limit 5.08x) |
| scale | reference-calls check | 4.23x | ≤ 5.08x | PASS | stage_copied_bytes 10939 → 46319 (4.23x, limit 5.08x) |
| scale | loans-of-one-local check | 4.19x | ≤ 5.11x | PASS | stage_copied_bytes 37092 → 155552 (4.19x, limit 5.11x) |
| scale | exclusive-loan-beside-patterns check | 4.95x | ≤ 5.85x | PASS | stage_copied_bytes 3075 → 15226 (4.95x, limit 5.85x) |
| scale | exclusive-loan-in-loops check | 4.84x | ≤ 6.03x | PASS | stage_fuel 2153022 → 10423990 (4.84x, limit 6.03x) |
| scale | views-of-many-enums check | 4.07x | ≤ 5.09x | PASS | lexed_bytes 15628 → 63628 (4.07x, limit 5.09x) |
| scale | crossing-closures check | 4.17x | ≤ 5.21x | PASS | lexed_bytes 5868 → 24468 (4.17x, limit 5.21x) |
| scale | many-traits-from-modules check | 4.25x | ≤ 5.31x | PASS | lexed_bytes 8904 → 37854 (4.25x, limit 5.31x) |
| scale | modules-of-one-type check | 4.24x | ≤ 5.21x | PASS | stage_fuel 120828913 → 512858165 (4.24x, limit 5.21x) |
| scale | chain-of-modules check | 4.27x | ≤ 5.2x | PASS | stage_fuel 105011043 → 448029511 (4.27x, limit 5.20x) |
| scale | chain-of-modules-with-a-trait check | 4.25x | ≤ 5.18x | PASS | stage_fuel 123987619 → 526617913 (4.25x, limit 5.18x) |
| scale | chain-of-modules-with-one-trait check | 4.22x | ≤ 5.17x | PASS | stage_fuel 172903255 → 730270063 (4.22x, limit 5.17x) |
| scale | chain-of-modules-with-own-traits check | 5.16x | ≤ 5.22x | PASS | stage_fuel 239833341 → 1237977487 (5.16x, limit 5.22x) |
| scale | linted-derives-of-a-ring-of-modules lint | 4.32x | ≤ 5.24x | PASS | stage_fuel 353480988 → 1526920369 (4.32x, limit 5.24x) |
| scale | linted-bodies lint | 4.14x | ≤ 5.18x | PASS | lexed_bytes 8008 → 33158 (4.14x, limit 5.18x) |
| scale | nested-functions build | 11.66x | ≤ 14.57x | PASS | lexed_bytes 387 → 4512 (11.66x, limit 14.57x) |
| scale | wide-functions build | 4.45x | ≤ 5.26x | PASS | module_bytes 15213 → 67634 (4.45x, limit 5.26x) |
| scale | ring-of-function-values build | 4.22x | ≤ 5.24x | PASS | module_bytes 11693 → 49320 (4.22x, limit 5.24x) |
| scale | chain-of-omitted-results build | 4.33x | ≤ 5.42x | PASS | lexed_bytes 1186 → 5138 (4.33x, limit 5.42x) |
| scale | moves-and-borrows build | 4.27x | ≤ 5.34x | PASS | lexed_bytes 6142 → 26242 (4.27x, limit 5.34x) |
| scale | captures build | 4.24x | ≤ 5.14x | PASS | stage_fuel 140761324 → 596367671 (4.24x, limit 5.14x) |
| scale | captures-of-siblings build | 4.29x | ≤ 5.23x | PASS | module_bytes 13880 → 59609 (4.29x, limit 5.23x) |
| scale | inputs-of-a-function-value build | 5.60x | ≤ 6.89x | PASS | stage_copied_bytes 4180 → 23401 (5.60x, limit 6.89x) |
| scale | copied-inputs-of-a-function-value build | 5.53x | ≤ 6.91x | PASS | stage_copied_bytes 21276 → 117727 (5.53x, limit 6.91x) |
| scale | copies-of-inputs build | 6.30x | ≤ 7.87x | PASS | lexed_bytes 2079 → 13094 (6.30x, limit 7.87x) |
| scale | waits-with-results build | 5.17x | ≤ 5.52x | PASS | stage_fuel 282292339 → 1458916782 (5.17x, limit 5.52x) |
| scale | waits-in-a-row build | 4.92x | ≤ 5.03x | PASS | stage_fuel 273652997 → 1347288198 (4.92x, limit 5.03x) |
| scale | waits-that-stay-live build | 4.61x | ≤ 5.4x | PASS | stage_fuel 141606111 → 652573411 (4.61x, limit 5.40x) |
| scale | waits-under-two-loops build | 4.65x | ≤ 5.12x | PASS | stage_fuel 472552867 → 2197495831 (4.65x, limit 5.12x) |
| scale | waits-under-twenty-loops build | 4.15x | ≤ 5.07x | PASS | stage_copied_bytes 1981047 → 8217261 (4.15x, limit 5.07x) |
| scale | loops-around-waits build | 1.17x | ≤ 1.25x | PASS | stage_fuel 3069692004 → 3602549598 (1.17x, limit 1.25x) |
| scale | loops-around-values build | 1.11x | ≤ 1.25x | PASS | stage_fuel 1471148165 → 1638983539 (1.11x, limit 1.25x) |
| scale | else-if-past-live-values build | 4.36x | ≤ 5.26x | PASS | stage_copied_bytes 750682 → 3270274 (4.36x, limit 5.26x) |
| scale | live-strings build | 4.33x | ≤ 5.13x | PASS | stage_copied_bytes 3731854 → 16152716 (4.33x, limit 5.13x) |
| scale | partial-drops build | 4.25x | ≤ 5.02x | PASS | stage_copied_bytes 474299 → 2016986 (4.25x, limit 5.02x) |
| scale | if-values build | 4.21x | ≤ 5.03x | PASS | stage_copied_bytes 195245 → 822765 (4.21x, limit 5.03x) |
| scale | ifs-of-and build | 4.33x | ≤ 5.03x | PASS | stage_copied_bytes 251688 → 1089072 (4.33x, limit 5.03x) |
| scale | ifs-of-or build | 4.33x | ≤ 5.03x | PASS | stage_copied_bytes 252432 → 1092066 (4.33x, limit 5.03x) |
| scale | ifs-of-not build | 4.38x | ≤ 5.03x | PASS | stage_copied_bytes 266842 → 1167847 (4.38x, limit 5.03x) |
| scale | whiles-of-and build | 4.46x | ≤ 5.03x | PASS | stage_copied_bytes 304302 → 1357401 (4.46x, limit 5.03x) |
| scale | if-elses-of-or build | 4.41x | ≤ 5.03x | PASS | stage_copied_bytes 362046 → 1595626 (4.41x, limit 5.03x) |
| scale | continues-of-and build | 4.51x | ≤ 5.03x | PASS | stage_copied_bytes 418394 → 1885822 (4.51x, limit 5.03x) |
| scale | dispatch-on-literals build | 4.43x | ≤ 5.09x | PASS | stage_copied_bytes 15534211 → 68767496 (4.43x, limit 5.09x) |
| scale | dispatch-on-strings build | 4.33x | ≤ 5.08x | PASS | stage_copied_bytes 2108099 → 9125443 (4.33x, limit 5.08x) |
| scale | matches-through-a-reference build | 4.51x | ≤ 5.07x | PASS | stage_copied_bytes 584864 → 2638900 (4.51x, limit 5.07x) |
| scale | closures-in-a-closure build | 4.50x | ≤ 5.08x | PASS | stage_copied_bytes 1026713 → 4618145 (4.50x, limit 5.08x) |
| scale | closures-twenty-deep build | 4.48x | ≤ 5.04x | PASS | stage_copied_bytes 1067618 → 4779506 (4.48x, limit 5.04x) |
| scale | joins-of-comparisons build | 4.40x | ≤ 5.05x | PASS | stage_copied_bytes 742078 → 3262874 (4.40x, limit 5.05x) |
| scale | deep-joins-of-comparisons build | 4.77x | ≤ 5.03x | PASS | stage_copied_bytes 5996417 → 28609849 (4.77x, limit 5.03x) |
| scale | depth-of-joins build | 6.84x | ≤ 7.64x | PASS | stage_copied_bytes 3548268 → 24265823 (6.84x, limit 7.64x) |
| scale | closures-with-strings build | 4.26x | ≤ 5.28x | PASS | stage_copied_bytes 614583 → 2618297 (4.26x, limit 5.28x) |
| scale | chain-of-structs build | 4.32x | ≤ 5.4x | PASS | lexed_bytes 6447 → 27846 (4.32x, limit 5.40x) |
| scale | chain-of-counted-structs build | 4.29x | ≤ 5.36x | PASS | lexed_bytes 7743 → 33192 (4.29x, limit 5.36x) |
| scale | chain-of-counted-structs build --release | 5.18x | ≤ 5.36x | PASS | stage_copied_bytes 1189996 → 6169133 (5.18x, limit 5.36x) |
| scale | chain-of-structs-by-value build | 4.39x | ≤ 5.36x | PASS | module_bytes 4057 → 17804 (4.39x, limit 5.36x) |
| scale | moved-fields build | 4.96x | ≤ 5.35x | PASS | stage_fuel 171981299 → 853703842 (4.96x, limit 5.35x) |
| scale | moved-fields-of-a-local build | 4.99x | ≤ 5.35x | PASS | stage_fuel 167085929 → 834165639 (4.99x, limit 5.35x) |
| scale | doubled-value build | 7.39x | ≤ 9.24x | PASS | lexed_bytes 188 → 1389 (7.39x, limit 9.24x) |
| scale | doubled-value-returned build | 7.36x | ≤ 9.2x | PASS | lexed_bytes 202 → 1487 (7.36x, limit 9.20x) |
| scale | doubled-value build --release | 2.73x | ≤ 3.08x | PASS | stage_copies 367 → 1003 (2.73x, limit 3.08x) |
| scale | list-of-a-doubled-byte build | 6.83x | ≤ 8.05x | PASS | allocs 448 → 3059 (6.83x, limit 8.05x) |
| scale | list-of-a-doubled-byte build --release | 9.38x | ≤ 8.05x | PASS | known superlinear, #3384: allocs 507 → 4755 (9.38x, limit 8.05x) |
| scale | structs-of-lists build --release | 4.08x | ≤ 5.09x | PASS | lexed_bytes 90218 → 367718 (4.08x, limit 5.09x) |
| scale | cloned-structs-of-lists build | 4.20x | ≤ 5.25x | PASS | lexed_bytes 5670 → 23820 (4.20x, limit 5.25x) |
| scale | powers build | 4.23x | ≤ 5x | PASS | stage_copied_bytes 1040196 → 4395927 (4.23x, limit 5.00x) |
| scale | links-of-methods build | 4.00x | ≤ 5x | PASS | lexed_bytes 23485 → 93985 (4.00x, limit 5.00x) |
| scale | minus-signs build | 4.24x | ≤ 5x | PASS | stage_copied_bytes 310980 → 1319591 (4.24x, limit 5.00x) |
| scale | reads-of-references build | 4.27x | ≤ 5x | PASS | stage_copied_bytes 144849 → 618420 (4.27x, limit 5.00x) |
| scale | staircase-match build | 10.04x | ≤ 12.55x | PASS | lexed_bytes 118 → 1185 (10.04x, limit 12.55x) |
| scale | widening-sites check | 6.43x | ≤ 7.5x | PASS | stage_copied_bytes 1079 → 6937 (6.43x, limit 7.50x) |
| scale | doubled-declarations check | 4.40x | ≤ 5.5x | PASS | lexed_bytes 1547 → 6808 (4.40x, limit 5.50x) |
| scale | aliases-top-first check | 4.71x | ≤ 5.27x | PASS | allocs 32401 → 152505 (4.71x, limit 5.27x) |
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
| fmt | hd fmt, 10k lines | 17 ms | ≤ 200 ms | PASS |  |
| fmt | second hd fmt changes nothing | no change | idempotent | PASS |  |
| check-cost | checked run time / unchecked run time | 2.52x | ≤ 1.30x | FAIL | median of 7 interleaved paired ratios; checked 267 ms, unchecked 107 ms |
| dev-speed | geomean dev / optimized | 1.22x | ≤ 4.00x | PASS | fib 1.00x (dev minus optimized 0.00 ms/run), sum 1.21x (dev minus optimized 0.90 ms/run), string-build 1.57x (dev minus optimized 1.03 ms/run), map 1.38x (dev minus optimized 1.13 ms/run), sort 1.01x (dev minus optimized 0.07 ms/run) |
| dev-speed | worst case dev / optimized | 1.57x | ≤ 10.00x | PASS | string-build |
| proptest-perf | property cases per second | 240k/s | ≥ 100k/s | PASS | 6000 extra cases took 25 ms; hd test, median of 3 |
| proptest-perf | time to shrink a known failure | 3.0 ms | ≤ 1000 ms | PASS | seed 7, minimum price 1000, shrink=500 minus shrink=0, median of 3 |
| unit-test-perf | 1,000 unit tests, warm | 70 ms | ≤ 1000 ms | PASS |  |
| unit-test-perf | overhead per unit test | 62 µs | ≤ 1000 µs | PASS | 0 selected: 5.0 ms, 100 tests: 14 ms |
| integration-test-perf | setup per integration test program | 0.3 ms | ≤ 20 ms | PASS | 0, 2, 10: 7.0, 7.0, 10.0 ms. Fitted startup 6.7 ms. |
| integration-test-perf | cost per doc test | 0.5 ms | ≤ 20 ms | PASS | 0, 2, 10: 7.0, 7.0, 12.0 ms. Fitted startup 6.5 ms. |

## Pillar 2

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| resources | script | - | completes | FAIL | num-hd cold exited 101: error: fft/tests/axes.hd:45:16: ambiguous-type: a type argument has several instantiations through its bound; write it explicitly &#124; error: fft/tests/axes.hd:46:16: ambiguous-type: a type argument has several instantiations through its bound; write it explicitly |
| long-session | RSS growth, REPL inputs 100 to 1000 | - | weekly | N/A | scheduled weekly on Sunday at 00 UTC |
| startup | hd --version: wall time | 2.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: CPU time | 0.5 ms | ≤ 20 ms | PASS | CPU per launch including shell overhead, 20 sequential invocations |
| startup | hd --version: peak RSS | 7.4 MB | ≤ 10.0 MB | PASS | peak resident set including shared pages |
| startup | hd check empty.hd, just written: wall time | 5.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: CPU time | 3.5 ms | ≤ 20 ms | PASS | CPU per launch including shell overhead, 20 sequential invocations |
| startup | hd check empty.hd, just written: peak RSS | 28.8 MB | ≤ 10.0 MB | FAIL | peak resident set including shared pages |
| startup | hd check empty.hd, settled: wall time | 4.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: CPU time | 3.5 ms | ≤ 20 ms | PASS | CPU per launch including shell overhead, 20 sequential invocations |
| startup | hd check empty.hd, settled: peak RSS | 28.7 MB | ≤ 10.0 MB | FAIL | peak resident set including shared pages |
| concurrency | same edits, p95 latency at N = 4 vs N = 1 | 2.16x | ≤ 1.50x | FAIL | same edits, 4 logical CPUs, p95 67 ms vs solo 31 ms, 60/s, CPU/completion 20 ms |
| concurrency | same edits, p95 latency at N = 16 vs N = 1 | 5.68x | ≤ 6.00x | PASS | same edits, 4 logical CPUs, p95 176 ms vs solo 31 ms, 91/s, CPU/completion 23 ms |
| concurrency | distinct edits, p95 latency at N = 4 vs N = 1 | 2.00x | ≤ 1.50x | FAIL | distinct edits, 4 logical CPUs, p95 62 ms vs solo 31 ms, 65/s, CPU/completion 38 ms |
| concurrency | distinct edits, p95 latency at N = 16 vs N = 1 | 6.52x | ≤ 6.00x | FAIL | distinct edits, 4 logical CPUs, p95 202 ms vs solo 31 ms, 79/s, CPU/completion 34 ms |
| disk | artifacts per worktree | 15170 B | ≤ 10.0 MB | PASS | 10 files, shared 17063622 B. Four trees: private 60680 B, shared 18140310 B, shared growth 1076688 B |
| disk | toolchain, once per machine | 49.2 MB | recorded, no target | PASS | toolchain files: /home/runner/work/hd-lang/hd-lang/target/dist/hd |
| parallel-speedup | speedup, 50k lines, 4 threads on 2 cores vs 1 | 1.98x | ≥ 1.20x | PASS | by --jobs |
| cache-contention | dependency cache, 8 concurrent fetches: no corruption | intact | no corruption | PASS |  |
| cache-contention | dependency cache, 8 concurrent fetches: fetched once | 361 B | one fetch | PASS | one check 361 pack bytes, 2 connections. Parallel: 2 connections |
| cache-contention | compilation cache, 8 concurrent checks: no corruption | intact | no corruption | PASS |  |
| cache-contention | compilation cache, 8 concurrent checks: modules checked | 9 | one cold check, zero warm | PASS | one cold check: 9.0 modules. Eight warm checks: 0.0. |
| cache-growth | cache size after 100 edits, cap 5 MB | 4.7 MB | ≤ 5.0 MB | PASS | cap set by HD_CACHE_MAX_SIZE |
| io-per-check | source files read, warm check after one edit | 1 | ≤ 1 | PASS | 79 stat'ed; 79 source files; edited src/m039.hd |
| fetch-dedup | connections to the remote, 4 worktrees | 2 | = the first worktree's | PASS | first tree 2 connections, 361 pack bytes. Four trees 361 pack bytes. |

## Pillar 3

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| runtime | expr-eval: native / go | 0.79x | ≤ 1.50x | PASS | validated output, median of 3 fresh processes, hd 120 ms, go 152 ms. Sampled 2 of 24 matched workloads. |
| runtime | expr-eval: native / rust | 0.88x | ≤ 1.50x | PASS | validated output, median of 3 fresh processes, hd 120 ms, rust 136 ms. Sampled 2 of 24 matched workloads. |
| runtime | plb2-sudoku: native / go | 1.06x | ≤ 1.50x | PASS | validated output, median of 3 fresh processes, hd 154 ms, go 145 ms. Sampled 2 of 24 matched workloads. |
| runtime | plb2-sudoku: native / rust | 0.95x | ≤ 1.50x | PASS | validated output, median of 3 fresh processes, hd 154 ms, rust 162 ms. Sampled 2 of 24 matched workloads. |
| allocations | guest allocator calls per iteration | unknown | zero in loops, at most one in a chain | N/A | requires checked audit runtime event counters |
| size-startup-heap | tiny program, release Wasm size | 5240 B | ≤ 2048 B | FAIL | benchmarks: fib 5165 B, sum 4995 B, string-build 7748 B, map 9112 B, sort 12052 B |
| size-startup-heap | tiny program, start to first output | 2.0 ms | ≤ 5.0 ms | PASS | release build, run as hd FILE.native |
| size-startup-heap | peak RSS above baseline, map: hd / Node | noise | ≤ 2.00x | N/A | process RSS above empty program: hd -0.1 MB, Node 14.4 MB. Guest heap unavailable. |
| size-startup-heap | peak RSS above baseline, string-build: hd / Node | noise | ≤ 2.00x | N/A | process RSS above empty program: hd 0.0 MB, Node 20.2 MB. Guest heap unavailable. |
| host-call-overhead | Console println, per call | 1.0 µs | ≤ 1.0 µs | FAIL | 100000 calls including I/O, less baseline; release build, run as hd FILE.native |
| host-call-overhead | Fs read_text!, per call | 2.9 µs | ≤ 10 µs | PASS | 10000 calls including I/O, less baseline; release build, run as hd FILE.native |
| host-call-overhead | serde boundary (list_dir!), per call | 6.5 µs | ≤ 5.0 µs | FAIL | 10000 calls including I/O, less baseline; release build, run as hd FILE.native |
| suspension-overhead | await of a ready value, per await | noise | ≤ 100 ns | N/A | no positive median difference from the empty loop |
| suspension-overhead | all! of two ready tasks, throughput | 44.4M/s | ≥ 1.0M/s | PASS | 45 ns per iteration; release build, run as hd FILE.native |
| suspension-overhead | race! of two ready tasks, throughput | 30.8M/s | ≥ 1.0M/s | PASS | 65 ns per iteration; release build, run as hd FILE.native |
| serde-throughput | JSON encode, hd / Node MB/s | 0.56x | ≥ 0.50x | PASS | 7 paired ratios, p25 0.55x, p75 0.56x; hd 408 MB/s (45488 B document), Node 727 MB/s; HD work 399 ms over 3750 repetitions, Node batches ≥500 ms; release build, run as hd FILE.native |
| serde-throughput | JSON decode, hd / Node MB/s | 0.85x | ≥ 0.50x | PASS | 7 paired ratios, p25 0.84x, p75 0.86x; hd 233 MB/s (45488 B document), Node 273 MB/s; HD work 469 ms over 2520 repetitions, Node batches ≥500 ms; release build, run as hd FILE.native |
| text-throughput | string build, hd / Node MB/s | 7.63x | ≥ 0.50x | PASS | 7 paired ratios, p25 7.43x, p75 7.81x; hd 1692 MB/s (1088890 B document), Node 222 MB/s; HD work 442 ms over 720 repetitions, Node batches ≥500 ms; release build, run as hd FILE.native |
| text-throughput | split, hd / Node MB/s | 3.43x | ≥ 0.50x | PASS | 7 paired ratios, p25 3.42x, p75 3.46x; hd 1489 MB/s (1088890 B document), Node 432 MB/s; HD work 502 ms over 720 repetitions, Node batches ≥500 ms; release build, run as hd FILE.native |
| text-throughput | regex find_all, hd / Node MB/s | 1.45x | ≥ 0.50x | PASS | 7 paired ratios, p25 1.43x, p75 1.48x; hd 198 MB/s (1088890 B document), Node 136 MB/s; HD work 604 ms over 115 repetitions, Node batches ≥500 ms; release build, run as hd FILE.native |
| dead-code | Wasm bytes per 1,000 lines | 7463 B | ≤ 10240 B | PASS | 14710 B at 1075 lines, 81886 B at 10076 lines; release build, run as hd FILE.wasm |
| dead-code | no unused std in the program | none | none | PASS | 920 B either way; checked sizes, and import and export names |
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
- [2026-12-19T17](daily/2026-12-19T17.json)
- [2026-12-19T03](daily/2026-12-19T03.json)
