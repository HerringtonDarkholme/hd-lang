# Daily goal metrics

Finished: 2026-12-29T19:59:39.580Z. Commit: a6c7f4e556c64defbdefd0adb1ca96c38667dfda.
Machine: ubuntu-latest, 4 CPUs (Intel(R) Xeon(R) 6975P-C).
Compiler: target/dist/hd.

510 passed, 15 failed, 19 n/a.

Timing movements of 10% or less are flagged as noise, not regressions.

## Changed since the previous run

- edit-latency: p50 check after a body edit: pass 47 ms → pass 30 ms
- edit-latency: p95 check after a body edit: pass 76 ms → pass 33 ms
- edit-latency: p50 check after a signature edit: fail 52 ms → pass 33 ms
- edit-latency: p95 check after a signature edit: pass 56 ms → pass 38 ms
- cold-check: median cold check, 10k lines: pass 247 ms → pass 218 ms
- build-latency: num-hd dev warm: pass 16 ms → pass 13 ms
- build-latency: num-hd dev edit: pass 222 ms → pass 173 ms
- test-latency: median edit-then-test: pass 133 ms → pass 73 ms
- pathological: overlapping-from: peak RSS at 4x: pass 91.9 MB → pass 73.0 MB
- pathological: deep-blocks: time at 4x: pass 34 ms → pass 18 ms
- pathological: deep-blocks: peak RSS at 4x: pass 83.6 MB → pass 66.0 MB
- pathological: deep-parens: time at 4x: pass 38 ms → pass 17 ms
- pathological: deep-parens: peak RSS at 4x: pass 83.6 MB → pass 65.5 MB
- pathological: method-chain: time at 4x: pass 37 ms → pass 24 ms
- pathological: method-chain: peak RSS at 4x: pass 86.7 MB → pass 65.9 MB
- pathological: iterator-chain: time at 4x: pass 47 ms → pass 32 ms
- pathological: iterator-chain: peak RSS at 4x: pass 86.8 MB → pass 68.3 MB
- pathological: wide-list-literal: time at 4x: pass 76 ms → pass 56 ms
- pathological: large-enum-match: time at 4x: pass 44 ms → pass 24 ms
- pathological: large-enum-match: peak RSS at 4x: pass 86.6 MB → pass 74.2 MB
- pathological: deep-generic: time at 4x: pass 34 ms → pass 21 ms
- pathological: deep-generic: peak RSS at 4x: pass 82.6 MB → pass 65.5 MB
- pathological: question-chain: time at 4x: pass 43 ms → pass 27 ms
- pathological: question-chain: peak RSS at 4x: pass 86.5 MB → pass 67.8 MB
- pathological: big-file: time at 4x: pass 196 ms → pass 140 ms
- pathological: big-file: growth exponent: pass 0.94 → pass 0.73
- scale: doubled-value build --release: pass 16.31x → pass 2.81x
- fmt: hd fmt, 10k lines: pass 41 ms → pass 30 ms
- check-cost: checked run time / unchecked run time: fail 2.53x → fail 2.14x
- dev-speed: worst case dev / optimized: pass 4.21x → pass 3.33x
- startup: hd --version: CPU time: pass 1.5 ms → pass 0.5 ms
- startup: hd check empty.hd, just written: wall time: pass 11 ms → pass 8.0 ms
- startup: hd check empty.hd, just written: CPU time: pass 11 ms → pass 6.0 ms
- startup: hd check empty.hd, settled: wall time: pass 11 ms → pass 8.0 ms
- startup: hd check empty.hd, settled: CPU time: pass 9.5 ms → pass 6.5 ms
- concurrency: same edits, p95 latency at N = 4 vs N = 1: fail 2.10x → fail 1.85x
- concurrency: same edits, p95 latency at N = 16 vs N = 1: fail 8.18x → pass 5.15x
- concurrency: distinct edits, p95 latency at N = 4 vs N = 1: fail 2.22x → fail 1.94x
- concurrency: distinct edits, p95 latency at N = 16 vs N = 1: fail 8.41x → fail 6.70x
- proptest-perf: time to shrink a known failure: pass 3.0 ms → pass 5.0 ms
- unit-test-perf: 1,000 unit tests, warm: pass 54 ms → pass 43 ms
- unit-test-perf: overhead per unit test: pass 36 µs → pass 31 µs
- integration-test-perf: setup per integration test program: pass 1.7 ms → pass 0.9 ms
- integration-test-perf: cost per doc test: pass 4.2 ms → pass 3.2 ms
- runtime: binary-trees: Wasmtime / go: pass 0.50x → pass 0.44x
- runtime: awfy-havlak: Wasmtime / go: pass 0.89x → pass 0.76x
- runtime: awfy-havlak: Wasmtime / rust: fail 1.64x → pass 1.42x
- size-startup-heap: tiny program, start to first output: fail 9.0 ms → pass 5.0 ms
- size-startup-heap: peak RSS above baseline, string-build: hd / Node: pass 0.01x → pass 0.00x
- host-call-overhead: Console println, per call: fail 2.9 µs → fail 1.1 µs
- host-call-overhead: Fs read_text!, per call: pass 8.9 µs → pass 3.0 µs
- host-call-overhead: serde boundary (list_dir!), per call: fail 16 µs → fail 6.9 µs
- suspension-overhead: all! of two ready tasks, throughput: pass 17.4M/s → pass 22.2M/s
- suspension-overhead: race! of two ready tasks, throughput: pass 10.5M/s → pass 13.3M/s
- text-throughput: string build, hd / Node MB/s: pass 8.01x → pass 6.65x
- text-throughput: split, hd / Node MB/s: pass 1.53x → pass 2.00x

## Pillar 1

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| edit-latency | p50 check after a body edit | 30 ms | ≤ 50 ms | PASS | body edits in order (ms): 30, 32, 31, 31, 33, 30, 29, 29, 30, 30, 31, 30, 31, 30, 33, 33, 33, 33, 30, 30 |
| edit-latency | p95 check after a body edit | 33 ms | ≤ 200 ms | PASS | body edits in order (ms): 30, 32, 31, 31, 33, 30, 29, 29, 30, 30, 31, 30, 31, 30, 33, 33, 33, 33, 30, 30 |
| edit-latency | p50 check after a signature edit | 33 ms | ≤ 50 ms | PASS | signature edits in order (ms): 32, 32, 35, 34, 34, 31, 33, 31, 33, 32, 32, 33, 38, 38, 34, 30, 33, 34, 35, 32 |
| edit-latency | p95 check after a signature edit | 38 ms | ≤ 200 ms | PASS | signature edits in order (ms): 32, 32, 35, 34, 34, 31, 33, 31, 33, 32, 32, 33, 38, 38, 34, 30, 33, 34, 35, 32 |
| cold-check | median cold check, 10k lines | 218 ms | ≤ 1000 ms | PASS |  |
| build-latency | num-hd dev cold | 1670 ms | successful completion | PASS | bench executable, two workers, wall time Timing change ≤10%: noise. |
| build-latency | num-hd dev warm | 13 ms | successful completion | PASS | bench executable, two workers, wall time |
| build-latency | num-hd dev edit | 173 ms | successful completion | PASS | bench executable, two workers, wall time |
| test-latency | median edit-then-test | 73 ms | ≤ 300 ms | PASS |  |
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
| pathological | overlapping-from: time at 4x | 57 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | overlapping-from: peak RSS at 4x | 73.0 MB | ≤ 200.0 MB | PASS |  |
| pathological | overlapping-from: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 39.0 → 57.0 ms, start-up 17.0 ms |
| pathological | deep-blocks: time at 4x | 18 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-blocks: peak RSS at 4x | 66.0 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-blocks: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 16.0 → 18.0 ms, start-up 17.0 ms |
| pathological | deep-parens: time at 4x | 17 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-parens: peak RSS at 4x | 65.5 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-parens: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 19.0 → 17.0 ms, start-up 17.0 ms |
| pathological | method-chain: time at 4x | 24 ms | ≤ 2000 ms | PASS |  |
| pathological | method-chain: peak RSS at 4x | 65.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | method-chain: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 18.0 → 24.0 ms, start-up 17.0 ms |
| pathological | iterator-chain: time at 4x | 32 ms | ≤ 2000 ms | PASS |  |
| pathological | iterator-chain: peak RSS at 4x | 68.3 MB | ≤ 200.0 MB | PASS |  |
| pathological | iterator-chain: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 22.0 → 32.0 ms, start-up 17.0 ms |
| pathological | wide-list-literal: time at 4x | 56 ms | ≤ 2000 ms | PASS |  |
| pathological | wide-list-literal: peak RSS at 4x | 93.6 MB | ≤ 200.0 MB | PASS |  |
| pathological | wide-list-literal: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 41.0 → 56.0 ms, start-up 17.0 ms |
| pathological | large-enum-match: time at 4x | 24 ms | ≤ 2000 ms | PASS |  |
| pathological | large-enum-match: peak RSS at 4x | 74.2 MB | ≤ 200.0 MB | PASS |  |
| pathological | large-enum-match: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 21.0 → 24.0 ms, start-up 17.0 ms |
| pathological | deep-generic: time at 4x | 21 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-generic: peak RSS at 4x | 65.5 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-generic: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 20.0 → 21.0 ms, start-up 17.0 ms |
| pathological | question-chain: time at 4x | 27 ms | ≤ 2000 ms | PASS |  |
| pathological | question-chain: peak RSS at 4x | 67.8 MB | ≤ 200.0 MB | PASS |  |
| pathological | question-chain: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 24.0 → 27.0 ms, start-up 17.0 ms |
| pathological | big-file: time at 4x | 140 ms | ≤ 2000 ms | PASS |  |
| pathological | big-file: peak RSS at 4x | 127.1 MB | ≤ 200.0 MB | PASS |  |
| pathological | big-file: growth exponent | 0.73 | ≤ 1.30 | PASS | 2x→4x; 91.0 → 140.0 ms, start-up 17.0 ms |
| scale | fn-items check | 4.01x | ≤ 5x | PASS | stage_copied_bytes 638604 → 2559168 (4.01x, limit 5.00x) |
| scale | fn-items fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | fn-items build | 4.10x | ≤ 5x | PASS | hashes 55875 → 229321 (4.10x, limit 5.00x) |
| scale | bang-chain check | 4.00x | ≤ 5x | PASS | stage_copied_bytes 584356 → 2338232 (4.00x, limit 5.00x) |
| scale | bang-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | bang-chain build | 4.11x | ≤ 5x | PASS | hashes 57315 → 235423 (4.11x, limit 5.00x) |
| scale | struct-items check | 4.15x | ≤ 5x | PASS | stage_fuel 201520187 → 836231047 (4.15x, limit 5.00x) |
| scale | struct-items fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | struct-items build | 4.14x | ≤ 5x | PASS | stage_fuel 717748624 → 2971768244 (4.14x, limit 5.00x) |
| scale | enum-items check | 4.04x | ≤ 5x | PASS | stage_fuel 653706872 → 2642553948 (4.04x, limit 5.00x) |
| scale | enum-items fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | enum-items build | 4.08x | ≤ 5x | PASS | hashes 76783 → 312917 (4.08x, limit 5.00x) |
| scale | trait-items check | 4.09x | ≤ 5x | PASS | stage_fuel 819705963 → 3348932010 (4.09x, limit 5.00x) |
| scale | trait-items fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | trait-items build | 4.07x | ≤ 5x | PASS | stage_fuel 2584755801 → 10524128723 (4.07x, limit 5.00x) |
| scale | impl-methods check | 4.05x | ≤ 5x | PASS | stage_fuel 307200175 → 1244553948 (4.05x, limit 5.00x) |
| scale | impl-methods fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | impl-methods build | 4.14x | ≤ 5x | PASS | stage_copied_bytes 3661934 → 15147429 (4.14x, limit 5.00x) |
| scale | traits-of-one-struct check | 4.08x | ≤ 5x | PASS | stage_fuel 601853504 → 2453029567 (4.08x, limit 5.00x) |
| scale | traits-of-one-struct fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | traits-of-one-struct build | 4.07x | ≤ 5x | PASS | stage_fuel 2021845436 → 8228043681 (4.07x, limit 5.00x) |
| scale | impls-of-one-trait check | 4.06x | ≤ 5x | PASS | stage_fuel 596067177 → 2421967976 (4.06x, limit 5.00x) |
| scale | impls-of-one-trait fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | impls-of-one-trait build | 4.09x | ≤ 5x | PASS | stage_copied_bytes 7741464 → 31650191 (4.09x, limit 5.00x) |
| scale | operator-impls check | 4.07x | ≤ 5x | PASS | stage_fuel 761226440 → 3095728609 (4.07x, limit 5.00x) |
| scale | operator-impls fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | operator-impls build | 4.05x | ≤ 5x | PASS | stage_fuel 2325064173 → 9424315233 (4.05x, limit 5.00x) |
| scale | derive-items check | 4.00x | ≤ 5x | PASS | stage_bodies 1750 → 7000 (4.00x, limit 5.00x) |
| scale | derive-items fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | derive-items build | 4.00x | ≤ 5x | PASS | stage_bodies 1750 → 7000 (4.00x, limit 5.00x) |
| scale | dyn-values check | 4.06x | ≤ 5x | PASS | stage_fuel 716583123 → 2906205009 (4.06x, limit 5.00x) |
| scale | dyn-values fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | dyn-values build | 4.21x | ≤ 5x | PASS | stage_copied_bytes 8123232 → 34161419 (4.21x, limit 5.00x) |
| scale | consts check | 4.01x | ≤ 5x | PASS | stage_copied_bytes 275185 → 1103373 (4.01x, limit 5.00x) |
| scale | consts fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | consts build | 4.11x | ≤ 5x | PASS | stage_fuel 326945080 → 1342928761 (4.11x, limit 5.00x) |
| scale | local-items check | 4.06x | ≤ 5x | PASS | stage_fuel 620174836 → 2517111751 (4.06x, limit 5.00x) |
| scale | local-items fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | local-items build | 4.25x | ≤ 5x | PASS | stage_copied_bytes 5626480 → 23890684 (4.25x, limit 5.00x) |
| scale | syntax-items check | 4.00x | ≤ 5x | PASS | stage_bodies 2601 → 10401 (4.00x, limit 5.00x) |
| scale | syntax-items fmt | 3.99x | ≤ 10x | PASS | alloc_bytes 644296 → 2570296 (3.99x, limit 10.00x) |
| scale | syntax-items build | 4.01x | ≤ 5x | PASS | stage_copied_bytes 29599267 → 118738040 (4.01x, limit 5.00x) |
| scale | struct-chain check | 4.07x | ≤ 5x | PASS | stage_fuel 116544624 → 473842233 (4.07x, limit 5.00x) |
| scale | struct-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | struct-chain-values check | 4.00x | ≤ 5x | PASS | stage_copied_bytes 305495 → 1222335 (4.00x, limit 5.00x) |
| scale | struct-chain-values fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | struct-chain-values build | 4.09x | ≤ 5x | PASS | hashes 27528 → 112688 (4.09x, limit 5.00x) |
| scale | modules check | 4.05x | ≤ 5x | PASS | hashes 7176 → 29052 (4.05x, limit 5.00x) |
| scale | modules fmt | 4.00x | ≤ 5x | PASS | allocs 22497 → 90001 (4.00x, limit 5.00x) |
| scale | modules build | 4.09x | ≤ 5x | PASS | hashes 89253 → 365203 (4.09x, limit 5.00x) |
| scale | use-names check | 4.03x | ≤ 5x | PASS | stage_fuel 341435938 → 1377148589 (4.03x, limit 5.00x) |
| scale | use-names fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | use-names build | 4.10x | ≤ 5x | PASS | hashes 55891 → 229337 (4.10x, limit 5.00x) |
| scale | generic-fns check | 4.09x | ≤ 5x | PASS | stage_fuel 393871459 → 1610794142 (4.09x, limit 5.00x) |
| scale | generic-fns fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-fns build | 4.07x | ≤ 5x | PASS | hashes 82771 → 336939 (4.07x, limit 5.00x) |
| scale | generic-params check | 4.00x | ≤ 5x | PASS | lexed_bytes 1800 → 7200 (4.00x, limit 5.00x) |
| scale | generic-params fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-params build | 4.00x | ≤ 5x | PASS | lexed_bytes 1800 → 7200 (4.00x, limit 5.00x) |
| scale | param-bounds check | 4.32x | ≤ 5x | PASS | stage_fuel 52035986 → 224808883 (4.32x, limit 5.00x) |
| scale | param-bounds fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | param-bounds build | 4.25x | ≤ 5x | PASS | stage_fuel 70855640 → 301457491 (4.25x, limit 5.00x) |
| scale | type-defaults check | 4.06x | ≤ 5x | PASS | stage_fuel 991771851 → 4024835770 (4.06x, limit 5.00x) |
| scale | type-defaults fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | type-defaults build | 4.09x | ≤ 5x | PASS | stage_copied_bytes 8360421 → 34228762 (4.09x, limit 5.00x) |
| scale | alias-chain check | 9.15x | ≤ 5x | PASS | accepted superlinear, types.limit.type-size: stage_fuel 166405377 → 1522029337 (9.15x, limit 5.00x) |
| scale | alias-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | alias-chain build | 8.45x | ≤ 5x | PASS | accepted superlinear, types.limit.type-size: stage_fuel 192433535 → 1626841378 (8.45x, limit 5.00x) |
| scale | row-chain check | 4.09x | ≤ 5x | PASS | stage_fuel 301779280 → 1235131930 (4.09x, limit 5.00x) |
| scale | row-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | row-chain build | 4.14x | ≤ 5x | PASS | stage_copied_bytes 4021489 → 16650970 (4.14x, limit 5.00x) |
| scale | row-traits check | 4.07x | ≤ 5x | PASS | stage_fuel 71331388 → 290172584 (4.07x, limit 5.00x) |
| scale | row-traits fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | row-traits build | 4.07x | ≤ 5x | PASS | stage_fuel 90832537 → 369912481 (4.07x, limit 5.00x) |
| scale | closures check | 4.03x | ≤ 5x | PASS | stage_copied_bytes 446340 → 1798780 (4.03x, limit 5.00x) |
| scale | closures fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | closures build | 4.33x | ≤ 5x | PASS | stage_copied_bytes 1987703 → 8615968 (4.33x, limit 5.00x) |
| scale | generic-local-fns check | 4.05x | ≤ 5x | PASS | stage_fuel 312635443 → 1265043603 (4.05x, limit 5.00x) |
| scale | generic-local-fns fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-local-fns build | 4.22x | ≤ 5x | PASS | stage_copied_bytes 3979988 → 16804313 (4.22x, limit 5.00x) |
| scale | let-statements check | 4.02x | ≤ 5x | PASS | stage_copied_bytes 262743 → 1056807 (4.02x, limit 5.00x) |
| scale | let-statements fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | let-statements build | 4.41x | ≤ 5x | PASS | stage_fuel 270546342 → 1192420842 (4.41x, limit 5.00x) |
| scale | matches check | 4.05x | ≤ 5x | PASS | stage_fuel 235807858 → 955513328 (4.05x, limit 5.00x) |
| scale | matches fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | matches build | 4.09x | ≤ 5x | PASS | stage_copied_bytes 1682009 → 6872249 (4.09x, limit 5.00x) |
| scale | enum-arms check | 4.02x | ≤ 5x | PASS | stage_fuel 99676146 → 401096832 (4.02x, limit 5.00x) |
| scale | enum-arms fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | enum-arms build | 4.04x | ≤ 5x | PASS | stage_copied_bytes 798099 → 3222537 (4.04x, limit 5.00x) |
| scale | tuple-patterns check | 4.02x | ≤ 5x | PASS | stage_copied_bytes 390446 → 1568322 (4.02x, limit 5.00x) |
| scale | tuple-patterns fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | tuple-patterns build | 4.03x | ≤ 5x | PASS | stage_copied_bytes 896802 → 3616844 (4.03x, limit 5.00x) |
| scale | range-patterns check | 4.03x | ≤ 5x | PASS | stage_fuel 458681140 → 1850563773 (4.03x, limit 5.00x) |
| scale | range-patterns fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | range-patterns build | 4.10x | ≤ 5x | PASS | hashes 55875 → 229321 (4.10x, limit 5.00x) |
| scale | wide-struct check | 4.01x | ≤ 5x | PASS | stage_copied_bytes 306669 → 1230481 (4.01x, limit 5.00x) |
| scale | wide-struct fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | wide-struct build | 4.12x | ≤ 5x | PASS | stage_fuel 271877583 → 1119313942 (4.12x, limit 5.00x) |
| scale | call-args check | 4.12x | ≤ 5x | PASS | stage_copied_bytes 12404 → 51120 (4.12x, limit 5.00x) |
| scale | call-args fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | call-args build | 4.00x | ≤ 5x | PASS | lexed_bytes 400 → 1600 (4.00x, limit 5.00x) |
| scale | binary-chain check | 4.12x | ≤ 5x | PASS | stage_copied_bytes 40055 → 164931 (4.12x, limit 5.00x) |
| scale | binary-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | binary-chain build | 4.18x | ≤ 5x | PASS | stage_copied_bytes 121705 → 509059 (4.18x, limit 5.00x) |
| scale | interpolation check | 4.10x | ≤ 5x | PASS | stage_copied_bytes 94685 → 387755 (4.10x, limit 5.00x) |
| scale | interpolation fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | interpolation build | 4.54x | ≤ 5x | PASS | stage_fuel 546678439 → 2480409779 (4.54x, limit 5.00x) |
| scale | list-literal check | 4.04x | ≤ 5x | PASS | stage_copied_bytes 87902 → 355466 (4.04x, limit 5.00x) |
| scale | list-literal fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | list-literal build | 4.07x | ≤ 5x | PASS | stage_copied_bytes 281283 → 1145806 (4.07x, limit 5.00x) |
| scale | method-chain check | 4.05x | ≤ 5x | PASS | stage_copied_bytes 83916 → 339664 (4.05x, limit 5.00x) |
| scale | method-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | method-chain build | 4.00x | ≤ 5x | PASS | lexed_bytes 8000 → 32000 (4.00x, limit 5.00x) |
| scale | pipe-chain check | 4.07x | ≤ 5x | PASS | stage_copied_bytes 38199 → 155575 (4.07x, limit 5.00x) |
| scale | pipe-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | pipe-chain build | 4.02x | ≤ 5x | PASS | stage_copied_bytes 169616 → 681459 (4.02x, limit 5.00x) |
| scale | question-chain check | 4.02x | ≤ 5x | PASS | stage_copied_bytes 196856 → 792168 (4.02x, limit 5.00x) |
| scale | question-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | question-chain build | 4.02x | ≤ 5x | PASS | stage_copied_bytes 560052 → 2249182 (4.02x, limit 5.00x) |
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
| scale | option-nest check | 4.27x | ≤ 5x | PASS | stage_copied_bytes 4606 → 19646 (4.27x, limit 5.00x) |
| scale | option-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | option-nest build | 4.54x | ≤ 5x | PASS | stage_copied_bytes 10281 → 46691 (4.54x, limit 5.00x) |
| scale | list-type-nest check | 4.11x | ≤ 5x | PASS | stage_copied_bytes 3796 → 15605 (4.11x, limit 5.00x) |
| scale | list-type-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | list-type-nest build | 4.58x | ≤ 5x | PASS | stage_copied_bytes 1160478 → 5319743 (4.58x, limit 5.00x) |
| scale | generic-nest check | 3.98x | ≤ 5x | PASS | stage_fuel 1141594 → 4548980 (3.98x, limit 5.00x) |
| scale | generic-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-nest build | 4.52x | ≤ 5x | PASS | hashes 423 → 1911 (4.52x, limit 5.00x) |
| scale | paren-nest check | 4.00x | ≤ 5x | PASS | stage_copied_bytes 1752 → 7008 (4.00x, limit 5.00x) |
| scale | paren-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | paren-nest build | 4.67x | ≤ 5x | PASS | stage_fuel 1570538 → 7340084 (4.67x, limit 5.00x) |
| scale | arith-nest check | 4.23x | ≤ 5x | PASS | stage_copied_bytes 4272 → 18051 (4.23x, limit 5.00x) |
| scale | arith-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | arith-nest build | 4.36x | ≤ 5x | PASS | stage_copied_bytes 12031 → 52502 (4.36x, limit 5.00x) |
| scale | bool-nest check | 4.19x | ≤ 5x | PASS | stage_copied_bytes 3208 → 13431 (4.19x, limit 5.00x) |
| scale | bool-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | bool-nest build | 4.42x | ≤ 5x | PASS | stage_copied_bytes 6588 → 29138 (4.42x, limit 5.00x) |
| scale | bit-nest check | 4.29x | ≤ 5x | PASS | stage_copied_bytes 8692 → 37308 (4.29x, limit 5.00x) |
| scale | bit-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | bit-nest build | 4.60x | ≤ 5x | PASS | stage_copied_bytes 18343 → 84397 (4.60x, limit 5.00x) |
| scale | tuple-nest check | 4.18x | ≤ 5x | PASS | stage_copied_bytes 5092 → 21286 (4.18x, limit 5.00x) |
| scale | tuple-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | tuple-nest build | 4.42x | ≤ 5x | PASS | stage_copied_bytes 12633 → 55869 (4.42x, limit 5.00x) |
| scale | tuple-nest-string check | 4.18x | ≤ 5x | PASS | stage_copied_bytes 5124 → 21408 (4.18x, limit 5.00x) |
| scale | tuple-nest-string fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | tuple-nest-string build | 4.21x | ≤ 5x | PASS | stage_fuel 23438530 → 98721473 (4.21x, limit 5.00x) |
| scale | if-expr-nest check | 4.05x | ≤ 5x | PASS | stage_copied_bytes 2921 → 11836 (4.05x, limit 5.00x) |
| scale | if-expr-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | if-expr-nest build | 4.16x | ≤ 5x | PASS | stage_fuel 2728716 → 11340567 (4.16x, limit 5.00x) |
| scale | call-nest check | 3.95x | ≤ 5x | PASS | stage_fuel 754637 → 2983978 (3.95x, limit 5.00x) |
| scale | call-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | call-nest build | 2.86x | ≤ 5x | PASS | stage_fuel 4532462 → 12955588 (2.86x, limit 5.00x) |
| scale | index-nest check | 4.22x | ≤ 5x | PASS | stage_copied_bytes 2478 → 10447 (4.22x, limit 5.00x) |
| scale | index-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | index-nest build | 4.22x | ≤ 5x | PASS | stage_copied_bytes 12163 → 51299 (4.22x, limit 5.00x) |
| scale | fn-nest check | 10.74x | ≤ 13.42x | PASS | lexed_bytes 1824 → 19584 (10.74x, limit 13.42x) |
| scale | fn-nest fmt | - | ≤ 13.42x | PASS | no counter reached the floor |
| scale | fn-nest build | 10.74x | ≤ 13.42x | PASS | lexed_bytes 1824 → 19584 (10.74x, limit 13.42x) |
| scale | module-path-nest check | 11.49x | ≤ 14.36x | PASS | lexed_bytes 1231 → 14143 (11.49x, limit 14.36x) |
| scale | module-path-nest fmt | 9.87x | ≤ 28.72x | PASS | alloc_bytes 107587 → 1061765 (9.87x, limit 28.72x) |
| scale | module-path-nest build | 11.49x | ≤ 14.36x | PASS | lexed_bytes 1231 → 14143 (11.49x, limit 14.36x) |
| scale | nested-functions-with-a-row check | 11.66x | ≤ 14.57x | PASS | lexed_bytes 387 → 4512 (11.66x, limit 14.57x) |
| scale | nested-generic-functions check | 11.09x | ≤ 13.86x | PASS | lexed_bytes 540 → 5989 (11.09x, limit 13.86x) |
| scale | wide-functions-with-a-row check | 4.16x | ≤ 5.2x | PASS | lexed_bytes 9678 → 40278 (4.16x, limit 5.20x) |
| scale | ring-of-function-values check | 4.15x | ≤ 5.18x | PASS | stage_fuel 76108436 → 315506580 (4.15x, limit 5.18x) |
| scale | omitted-results check | 4.12x | ≤ 5.15x | PASS | lexed_bytes 6488 → 26740 (4.12x, limit 5.15x) |
| scale | omitted-results-from-main check | 4.12x | ≤ 5.15x | PASS | lexed_bytes 6488 → 26740 (4.12x, limit 5.15x) |
| scale | omitted-results-reading-a-binding check | 4.12x | ≤ 5.15x | PASS | lexed_bytes 6488 → 26740 (4.12x, limit 5.15x) |
| scale | omitted-results-in-a-cycle check | 4.12x | ≤ 5.15x | PASS | lexed_bytes 6484 → 26734 (4.12x, limit 5.15x) |
| scale | omitted-results-reading-a-later-binding check | 4.12x | ≤ 5.15x | PASS | lexed_bytes 6488 → 26740 (4.12x, limit 5.15x) |
| scale | omitted-results-naming-a-later-binding check | 4.12x | ≤ 5.15x | PASS | lexed_bytes 6488 → 26740 (4.12x, limit 5.15x) |
| scale | inferred-results-and-rows check | 4.35x | ≤ 5.43x | PASS | lexed_bytes 2242 → 9742 (4.35x, limit 5.43x) |
| scale | rows-in-a-ring check | 4.07x | ≤ 5.08x | PASS | lexed_bytes 14668 → 59668 (4.07x, limit 5.08x) |
| scale | rows-through-a-hub check | 4.06x | ≤ 5.07x | PASS | lexed_bytes 19380 → 78630 (4.06x, limit 5.07x) |
| scale | rows-in-a-call-cycle check | 4.16x | ≤ 5.19x | PASS | stage_fuel 60148719 → 250193152 (4.16x, limit 5.19x) |
| scale | rows-in-a-wide-call-cycle check | 4.26x | ≤ 5.32x | PASS | lexed_bytes 34720 → 147820 (4.26x, limit 5.32x) |
| scale | rows-callee-first check | 4.16x | ≤ 5.19x | PASS | stage_fuel 60086090 → 249955619 (4.16x, limit 5.19x) |
| scale | rows-callee-first-wide check | 4.21x | ≤ 5.26x | PASS | lexed_bytes 35224 → 148324 (4.21x, limit 5.26x) |
| scale | same-named-methods check | 4.11x | ≤ 5.05x | PASS | stage_fuel 407411230 → 1675560595 (4.11x, limit 5.05x) |
| scale | generic-aliases check | 5.09x | ≤ 5.54x | PASS | stage_fuel 9601173 → 48822027 (5.09x, limit 5.54x) |
| scale | generic-aliases-unmet check | 5.37x | ≤ 5.54x | PASS | stage_fuel 10268241 → 55147718 (5.37x, limit 5.54x) |
| scale | generic-aliases-of-a-type check | 4.99x | ≤ 5.54x | PASS | stage_fuel 10688115 → 53348720 (4.99x, limit 5.54x) |
| scale | aliases-past-the-depth check | 4.32x | ≤ 5.32x | PASS | allocs 65048 → 281195 (4.32x, limit 5.32x) |
| scale | public-aliases-past-the-depth check | 4.32x | ≤ 5.28x | PASS | allocs 65051 → 281203 (4.32x, limit 5.28x) |
| scale | chain-of-structs check | 4.20x | ≤ 5.25x | PASS | lexed_bytes 14228 → 59727 (4.20x, limit 5.25x) |
| scale | chain-of-generic-structs check | 4.09x | ≤ 5.11x | PASS | lexed_bytes 19166 → 78416 (4.09x, limit 5.11x) |
| scale | users-of-a-growing-struct check | 4.28x | ≤ 5.35x | PASS | lexed_bytes 1556 → 6656 (4.28x, limit 5.35x) |
| scale | calls-on-a-growing-struct check | 4.09x | ≤ 5.12x | PASS | lexed_bytes 9988 → 40888 (4.09x, limit 5.12x) |
| scale | ring-of-growing-structs check | 4.24x | ≤ 5.3x | PASS | lexed_bytes 5562 → 23562 (4.24x, limit 5.30x) |
| scale | ring-of-structs check | 4.21x | ≤ 5.18x | PASS | stage_fuel 39567889 → 166551455 (4.21x, limit 5.18x) |
| scale | chain-of-moved-structs check | 4.31x | ≤ 5.38x | PASS | lexed_bytes 6880 → 29630 (4.31x, limit 5.38x) |
| scale | chain-of-moved-newtypes check | 4.34x | ≤ 5.43x | PASS | lexed_bytes 5776 → 25076 (4.34x, limit 5.43x) |
| scale | chain-into-a-ring-of-structs check | 4.15x | ≤ 5.18x | PASS | lexed_bytes 5530 → 22930 (4.15x, limit 5.18x) |
| scale | comb-of-struct-rings check | 4.15x | ≤ 5.19x | PASS | lexed_bytes 18266 → 75866 (4.15x, limit 5.19x) |
| scale | doubled-references check | 4.53x | ≤ 5.66x | PASS | lexed_bytes 374 → 1694 (4.53x, limit 5.66x) |
| scale | chain-of-list-types check | 4.61x | ≤ 5.62x | PASS | stage_copied_bytes 6439 → 29699 (4.61x, limit 5.62x) |
| scale | doubled-open-literals check | 4.53x | ≤ 5.66x | PASS | lexed_bytes 374 → 1694 (4.53x, limit 5.66x) |
| scale | doubled-tuple-in-a-generic-call check | 4.53x | ≤ 5.66x | PASS | lexed_bytes 374 → 1694 (4.53x, limit 5.66x) |
| scale | doubled-tuple-through-aliases check | 4.52x | ≤ 5.66x | PASS | lexed_bytes 749 → 3389 (4.52x, limit 5.66x) |
| scale | doubled-projection check | 4.33x | ≤ 5.42x | PASS | lexed_bytes 540 → 2340 (4.33x, limit 5.42x) |
| scale | doubled-parameter check | 4.33x | ≤ 5.42x | PASS | lexed_bytes 540 → 2340 (4.33x, limit 5.42x) |
| scale | doubled-struct-at-wire check | 4.46x | ≤ 5.57x | PASS | stage_copied_bytes 7231 → 32269 (4.46x, limit 5.57x) |
| scale | doubled-struct-at-a-marker check | 4.46x | ≤ 5.57x | PASS | stage_copied_bytes 7231 → 32269 (4.46x, limit 5.57x) |
| scale | nest-of-generic-calls check | 5.33x | ≤ 6.5x | PASS | stage_fuel 786111 → 4193497 (5.33x, limit 6.50x) |
| scale | nest-of-a-parameter check | 5.53x | ≤ 6.5x | PASS | stage_fuel 758067 → 4189458 (5.53x, limit 6.50x) |
| scale | nest-of-nine-parameters check | 5.26x | ≤ 6.5x | PASS | stage_fuel 3061585 → 16097257 (5.26x, limit 6.50x) |
| scale | aliases-that-do-not-copy check | 6.72x | ≤ 5.59x | PASS | known superlinear, #3384: stage_copied_bytes 29736 → 199898 (6.72x, limit 5.59x) |
| scale | variants-with-shared-data check | 4.26x | ≤ 5.32x | PASS | lexed_bytes 10744 → 45744 (4.26x, limit 5.32x) |
| scale | self-recursive-bounds check | 4.35x | ≤ 5.43x | PASS | lexed_bytes 568 → 2468 (4.35x, limit 5.43x) |
| scale | wide-local-headers check | 4.38x | ≤ 5.48x | PASS | lexed_bytes 1464 → 6414 (4.38x, limit 5.48x) |
| scale | nested-local-headers check | 9.92x | ≤ 12.4x | PASS | lexed_bytes 288 → 2858 (9.92x, limit 12.40x) |
| scale | wide-header-outlives check | 4.16x | ≤ 5.21x | PASS | lexed_bytes 6256 → 26056 (4.16x, limit 5.21x) |
| scale | deep-header-outlives check | 6.12x | ≤ 7.5x | PASS | stage_fuel 1316645 → 8060982 (6.12x, limit 7.50x) |
| scale | marker-of-growing-enums check | 4.38x | ≤ 5.38x | PASS | stage_fuel 606274726 → 2653054410 (4.38x, limit 5.38x) |
| scale | marker-that-enums-lack check | 4.38x | ≤ 5.38x | PASS | stage_fuel 609674626 → 2668022469 (4.38x, limit 5.38x) |
| scale | derived-types check | 4.17x | ≤ 5.21x | PASS | lexed_bytes 23848 → 99448 (4.17x, limit 5.21x) |
| scale | local-types check | 4.06x | ≤ 5.08x | PASS | lexed_bytes 30570 → 124170 (4.06x, limit 5.08x) |
| scale | nested-ifs check | 12.72x | ≤ 15.89x | PASS | lexed_bytes 1816 → 23092 (12.72x, limit 15.89x) |
| scale | nested-matches check | 13.99x | ≤ 17.49x | PASS | lexed_bytes 1480 → 20710 (13.99x, limit 17.49x) |
| scale | nested-closures check | 11.47x | ≤ 14.33x | PASS | lexed_bytes 688 → 7888 (11.47x, limit 14.33x) |
| scale | nested-functions check | 10.64x | ≤ 13.3x | PASS | lexed_bytes 784 → 8344 (10.64x, limit 13.30x) |
| scale | nested-loops check | 12.50x | ≤ 15.63x | PASS | lexed_bytes 1864 → 23302 (12.50x, limit 15.63x) |
| scale | nested-parentheses check | 4.22x | ≤ 5.22x | PASS | stage_copied_bytes 3722 → 15717 (4.22x, limit 5.22x) |
| scale | long-sum check | 4.06x | ≤ 5.01x | PASS | stage_copied_bytes 85429 → 347181 (4.06x, limit 5.01x) |
| scale | long-list check | 4.06x | ≤ 5.01x | PASS | stage_copied_bytes 155212 → 629964 (4.06x, limit 5.01x) |
| scale | many-statements check | 4.05x | ≤ 5.06x | PASS | lexed_bytes 21170 → 85670 (4.05x, limit 5.06x) |
| scale | generic-calls check | 4.08x | ≤ 5.03x | PASS | stage_copied_bytes 67908 → 276972 (4.08x, limit 5.03x) |
| scale | deferred-questions check | 4.08x | ≤ 5.03x | PASS | stage_copied_bytes 112398 → 458054 (4.08x, limit 5.03x) |
| scale | literals-solved-later check | 4.13x | ≤ 5.16x | PASS | lexed_bytes 12472 → 51472 (4.13x, limit 5.16x) |
| scale | many-mutable-locals check | 4.14x | ≤ 5.17x | PASS | lexed_bytes 42404 → 175404 (4.14x, limit 5.17x) |
| scale | using-bindings check | 4.10x | ≤ 5.09x | PASS | stage_fuel 393779531 → 1612544082 (4.10x, limit 5.09x) |
| scale | function-values-used-widely check | 4.16x | ≤ 5.08x | PASS | stage_copied_bytes 32976 → 137036 (4.16x, limit 5.08x) |
| scale | function-values-used-deeply check | 6.88x | ≤ 24.23x | PASS | stage_copied_bytes 583 → 4011 (6.88x, limit 24.23x) |
| scale | chain-of-function-values check | 4.12x | ≤ 5.15x | PASS | lexed_bytes 10104 → 41607 (4.12x, limit 5.15x) |
| scale | closure-choices-of-4 check | 12.83x | ≤ 16.04x | PASS | lexed_bytes 240 → 3080 (12.83x, limit 16.04x) |
| scale | closure-choices-of-12 check | 12.83x | ≤ 16.04x | PASS | lexed_bytes 240 → 3080 (12.83x, limit 16.04x) |
| scale | pushes-to-top-level-lists check | 4.12x | ≤ 5.15x | PASS | lexed_bytes 24190 → 99690 (4.12x, limit 5.15x) |
| scale | chain-of-constants check | 4.33x | ≤ 5.41x | PASS | lexed_bytes 8254 → 35754 (4.33x, limit 5.41x) |
| scale | top-level-constants check | 4.24x | ≤ 5.3x | PASS | lexed_bytes 38155 → 161655 (4.24x, limit 5.30x) |
| scale | wide-const-inference check | 5.01x | ≤ 6.4x | PASS | stage_copied_bytes 1742 → 8734 (5.01x, limit 6.40x) |
| scale | deep-const-inference check | 6.66x | ≤ 8.15x | PASS | stage_fuel 1351807 → 9000697 (6.66x, limit 8.15x) |
| scale | const-inference-of-a-local-function check | 4.08x | ≤ 5.03x | PASS | stage_copied_bytes 57648 → 235024 (4.08x, limit 5.03x) |
| scale | const-inference-across-bodies check | 4.04x | ≤ 5.06x | PASS | lexed_bytes 15766 → 63766 (4.04x, limit 5.06x) |
| scale | prefix-operators check | 4.12x | ≤ 5.01x | PASS | stage_copied_bytes 34687 → 143063 (4.12x, limit 5.01x) |
| scale | joined-list check | 4.47x | ≤ 5.59x | PASS | lexed_bytes 2882 → 12882 (4.47x, limit 5.59x) |
| scale | newtype-constructors check | 4.10x | ≤ 5.12x | PASS | lexed_bytes 9302 → 38102 (4.10x, limit 5.12x) |
| scale | nested-newtype-constructors check | 6.03x | ≤ 7.5x | PASS | stage_copied_bytes 144206 → 868912 (6.03x, limit 7.50x) |
| scale | function-arguments-across-bodies check | 4.12x | ≤ 5.15x | PASS | lexed_bytes 5480 → 22580 (4.12x, limit 5.15x) |
| scale | function-arguments-nested check | 6.21x | ≤ 7.5x | PASS | stage_copied_bytes 1006 → 6245 (6.21x, limit 7.50x) |
| scale | calls-that-know-their-caller check | 4.04x | ≤ 5.01x | PASS | stage_copied_bytes 411689 → 1662689 (4.04x, limit 5.01x) |
| scale | small-functions check | 4.03x | ≤ 5.03x | PASS | stage_fuel 116958328 → 471569848 (4.03x, limit 5.03x) |
| scale | many-fields check | 4.17x | ≤ 5.21x | PASS | lexed_bytes 17218 → 71718 (4.17x, limit 5.21x) |
| scale | wide-values-compared check | 4.06x | ≤ 5.08x | PASS | lexed_bytes 18598 → 75598 (4.06x, limit 5.08x) |
| scale | match-of-an-enum check | 4.20x | ≤ 5.25x | PASS | lexed_bytes 14186 → 59553 (4.20x, limit 5.25x) |
| scale | wide-exhaustive-match check | 4.28x | ≤ 5.35x | PASS | lexed_bytes 14622 → 62622 (4.28x, limit 5.35x) |
| scale | deep-exhaustive-match check | 14.16x | ≤ 17.7x | PASS | lexed_bytes 33225 → 470431 (14.16x, limit 17.70x) |
| scale | match-of-tuples check | 4.21x | ≤ 5.26x | PASS | lexed_bytes 13236 → 55737 (4.21x, limit 5.26x) |
| scale | match-of-structs check | 4.15x | ≤ 5.19x | PASS | lexed_bytes 18714 → 77715 (4.15x, limit 5.19x) |
| scale | match-of-literals check | 4.20x | ≤ 5.25x | PASS | lexed_bytes 16863 → 70863 (4.20x, limit 5.25x) |
| scale | match-of-strings check | 4.17x | ≤ 5.22x | PASS | lexed_bytes 19857 → 82857 (4.17x, limit 5.22x) |
| scale | match-of-negative-floats check | 4.15x | ≤ 5.18x | PASS | lexed_bytes 9856 → 40857 (4.15x, limit 5.18x) |
| scale | match-with-guards check | 4.13x | ≤ 5.17x | PASS | lexed_bytes 10852 → 44853 (4.13x, limit 5.17x) |
| scale | match-of-literals-and-ranges check | 4.29x | ≤ 5.36x | PASS | lexed_bytes 10638 → 45639 (4.29x, limit 5.36x) |
| scale | nest-of-tuples check | 4.70x | ≤ 5.72x | PASS | stage_copied_bytes 4031 → 18961 (4.70x, limit 5.72x) |
| scale | nest-of-options check | 4.75x | ≤ 5.58x | PASS | stage_copied_bytes 3737 → 17768 (4.75x, limit 5.58x) |
| scale | nest-of-referenced-patterns check | 4.81x | ≤ 5.85x | PASS | stage_copied_bytes 9202 → 44247 (4.81x, limit 5.85x) |
| scale | match-of-two-arms-per-column check | 3.44x | ≤ 50.88x | PASS | lexed_bytes 914 → 3144 (3.44x, limit 50.88x) |
| scale | local-traits-of-one-method check | 4.18x | ≤ 5.15x | PASS | stage_fuel 201031526 → 840519757 (4.18x, limit 5.15x) |
| scale | bounded-traits-of-one-method check | 4.20x | ≤ 5.24x | PASS | lexed_bytes 36336 → 152436 (4.20x, limit 5.24x) |
| scale | inherent-members-of-one-name check | 4.12x | ≤ 5.05x | PASS | stage_fuel 314332938 → 1293971393 (4.12x, limit 5.05x) |
| scale | same-name-traits check | 4.20x | ≤ 5.25x | PASS | lexed_bytes 21292 → 89392 (4.20x, limit 5.25x) |
| scale | calls-of-one-trait check | 4.18x | ≤ 5.23x | PASS | lexed_bytes 10748 → 44948 (4.18x, limit 5.23x) |
| scale | calls-beside-a-blanket check | 4.18x | ≤ 5.23x | PASS | lexed_bytes 10748 → 44948 (4.18x, limit 5.23x) |
| scale | struct-of-many-traits check | 4.23x | ≤ 5.28x | PASS | lexed_bytes 11712 → 49512 (4.23x, limit 5.28x) |
| scale | bound-dispatch check | 4.06x | ≤ 5.08x | PASS | lexed_bytes 18994 → 77194 (4.06x, limit 5.08x) |
| scale | trait-value-dispatch check | 4.07x | ≤ 5.09x | PASS | lexed_bytes 23244 → 94644 (4.07x, limit 5.09x) |
| scale | nested-method-choice check | 4.90x | ≤ 5.94x | PASS | stage_copied_bytes 3334 → 16331 (4.90x, limit 5.94x) |
| scale | instance-per-argument check | 4.66x | ≤ 5.22x | PASS | stage_fuel 147638590 → 688604138 (4.66x, limit 5.22x) |
| scale | method-calls-through-bounds check | 4.41x | ≤ 5.34x | PASS | stage_fuel 50655170 → 223158468 (4.41x, limit 5.34x) |
| scale | associated-calls-through-bounds check | 4.37x | ≤ 5.36x | PASS | stage_fuel 42386951 → 185265912 (4.37x, limit 5.36x) |
| scale | row-of-traits-reversed check | 4.24x | ≤ 5.3x | PASS | lexed_bytes 7220 → 30620 (4.24x, limit 5.30x) |
| scale | failing-calls-of-shared-traits check | 5.00x | ≤ 5.24x | PASS | stage_fuel 136875656 → 683949785 (5.00x, limit 5.24x) |
| scale | failing-calls-of-own-traits check | 5.06x | ≤ 5.27x | PASS | stage_fuel 127726448 → 645799388 (5.06x, limit 5.27x) |
| scale | opaque-results check | 4.54x | ≤ 5.68x | PASS | lexed_bytes 244 → 1108 (4.54x, limit 5.68x) |
| scale | supplied-requirements check | 4.20x | ≤ 5.08x | PASS | stage_copied_bytes 38259 → 160550 (4.20x, limit 5.08x) |
| scale | supplied-requirements-under-providers check | 6.17x | ≤ 7.71x | PASS | lexed_bytes 3156 → 19476 (6.17x, limit 7.71x) |
| scale | supplied-requirements-across-bodies check | 4.83x | ≤ 5.23x | PASS | stage_fuel 118250706 → 570987346 (4.83x, limit 5.23x) |
| scale | competing-scopes check | 4.12x | ≤ 5.15x | PASS | lexed_bytes 10862 → 44762 (4.12x, limit 5.15x) |
| scale | constrained-competing-scopes check | 4.15x | ≤ 5.15x | PASS | stage_copied_bytes 247360 → 1027312 (4.15x, limit 5.15x) |
| scale | wide-outlives check | 4.41x | ≤ 5.2x | PASS | stage_fuel 78079319 → 344024359 (4.41x, limit 5.20x) |
| scale | deep-outlives check | 6.56x | ≤ 8.21x | PASS | lexed_bytes 234 → 1536 (6.56x, limit 8.21x) |
| scale | wide-outlives-with-constants check | 4.38x | ≤ 5.18x | PASS | stage_fuel 89998203 → 394500903 (4.38x, limit 5.18x) |
| scale | deep-outlives-with-constants check | 6.44x | ≤ 8.04x | PASS | lexed_bytes 303 → 1950 (6.44x, limit 8.04x) |
| scale | wide-outlives-by-head check | 4.66x | ≤ 5.21x | PASS | stage_fuel 81785271 → 381415653 (4.66x, limit 5.21x) |
| scale | deep-outlives-by-head check | 6.56x | ≤ 8.21x | PASS | lexed_bytes 234 → 1536 (6.56x, limit 8.21x) |
| scale | wide-outlives-by-argument check | 5.03x | ≤ 5.19x | PASS | stage_fuel 80970349 → 407599409 (5.03x, limit 5.19x) |
| scale | deep-outlives-by-argument check | 6.74x | ≤ 7.5x | PASS | stage_fuel 2679482 → 18050376 (6.74x, limit 7.50x) |
| scale | conversions-with-outlives check | 4.23x | ≤ 5.2x | PASS | stage_copied_bytes 34962 → 147750 (4.23x, limit 5.20x) |
| scale | conversions-with-deep-outlives check | 6.14x | ≤ 7.68x | PASS | lexed_bytes 234 → 1437 (6.14x, limit 7.68x) |
| scale | copies-that-close check | 4.21x | ≤ 5.26x | PASS | lexed_bytes 2246 → 9446 (4.21x, limit 5.26x) |
| scale | copies-that-do-not-close check | 4.21x | ≤ 5.26x | PASS | lexed_bytes 2246 → 9446 (4.21x, limit 5.26x) |
| scale | element-loans check | 4.21x | ≤ 5.26x | PASS | lexed_bytes 4394 → 18494 (4.21x, limit 5.26x) |
| scale | element-pushes check | 4.12x | ≤ 5.08x | PASS | stage_copied_bytes 59422 → 244727 (4.12x, limit 5.08x) |
| scale | reference-calls check | 4.17x | ≤ 5.08x | PASS | stage_copied_bytes 37806 → 157522 (4.17x, limit 5.08x) |
| scale | loans-of-one-local check | 4.09x | ≤ 5.11x | PASS | lexed_bytes 9956 → 40706 (4.09x, limit 5.11x) |
| scale | exclusive-loan-beside-patterns check | 4.79x | ≤ 5.85x | PASS | stage_copied_bytes 9246 → 44311 (4.79x, limit 5.85x) |
| scale | exclusive-loan-in-loops check | 4.82x | ≤ 6.03x | PASS | stage_copied_bytes 7874 → 37962 (4.82x, limit 6.03x) |
| scale | views-of-many-enums check | 4.07x | ≤ 5.09x | PASS | lexed_bytes 15628 → 63628 (4.07x, limit 5.09x) |
| scale | crossing-closures check | 4.17x | ≤ 5.21x | PASS | lexed_bytes 5868 → 24468 (4.17x, limit 5.21x) |
| scale | many-traits-from-modules check | 4.25x | ≤ 5.31x | PASS | lexed_bytes 8904 → 37854 (4.25x, limit 5.31x) |
| scale | modules-of-one-type check | 4.18x | ≤ 5.21x | PASS | stage_fuel 152839087 → 638977012 (4.18x, limit 5.21x) |
| scale | chain-of-modules check | 4.19x | ≤ 5.2x | PASS | stage_fuel 136222271 → 571333145 (4.19x, limit 5.20x) |
| scale | chain-of-modules-with-a-trait check | 4.19x | ≤ 5.18x | PASS | stage_fuel 159372012 → 667600876 (4.19x, limit 5.18x) |
| scale | chain-of-modules-with-one-trait check | 4.16x | ≤ 5.17x | PASS | stage_fuel 215643622 → 897504124 (4.16x, limit 5.17x) |
| scale | chain-of-modules-with-own-traits check | 4.93x | ≤ 5.22x | PASS | stage_fuel 292632547 → 1443625693 (4.93x, limit 5.22x) |
| scale | linted-derives-of-a-ring-of-modules lint | 5.15x | ≤ 5.24x | PASS | stage_fuel 934171008 → 4809832695 (5.15x, limit 5.24x) |
| scale | linted-bodies lint | 4.14x | ≤ 5.18x | PASS | lexed_bytes 16016 → 66316 (4.14x, limit 5.18x) |
| scale | nested-functions build | 11.66x | ≤ 14.57x | PASS | lexed_bytes 387 → 4512 (11.66x, limit 14.57x) |
| scale | wide-functions build | 4.45x | ≤ 5.26x | PASS | module_bytes 15214 → 67645 (4.45x, limit 5.26x) |
| scale | ring-of-function-values build | 4.21x | ≤ 5.24x | PASS | module_bytes 11995 → 50525 (4.21x, limit 5.24x) |
| scale | chain-of-omitted-results build | 4.33x | ≤ 5.42x | PASS | lexed_bytes 1186 → 5138 (4.33x, limit 5.42x) |
| scale | moves-and-borrows build | 4.27x | ≤ 5.34x | PASS | lexed_bytes 6142 → 26242 (4.27x, limit 5.34x) |
| scale | captures build | 4.24x | ≤ 5.14x | PASS | stage_fuel 148988140 → 632014559 (4.24x, limit 5.14x) |
| scale | captures-of-siblings build | 4.29x | ≤ 5.23x | PASS | module_bytes 13880 → 59611 (4.29x, limit 5.23x) |
| scale | inputs-of-a-function-value build | 5.72x | ≤ 6.89x | PASS | stage_fuel 3226901 → 18457708 (5.72x, limit 6.89x) |
| scale | copied-inputs-of-a-function-value build | 5.61x | ≤ 6.91x | PASS | stage_fuel 9979517 → 56013464 (5.61x, limit 6.91x) |
| scale | copies-of-inputs build | 6.30x | ≤ 7.87x | PASS | lexed_bytes 2079 → 13094 (6.30x, limit 7.87x) |
| scale | waits-with-results build | 4.95x | ≤ 5.52x | PASS | stage_fuel 343351606 → 1700330104 (4.95x, limit 5.52x) |
| scale | waits-in-a-row build | 4.69x | ≤ 5.03x | PASS | stage_fuel 301715999 → 1414962397 (4.69x, limit 5.03x) |
| scale | waits-that-stay-live build | 4.61x | ≤ 5.4x | PASS | stage_fuel 161410795 → 744709408 (4.61x, limit 5.40x) |
| scale | waits-under-two-loops build | 4.43x | ≤ 5.12x | PASS | stage_fuel 529240415 → 2344920985 (4.43x, limit 5.12x) |
| scale | waits-under-twenty-loops build | 4.32x | ≤ 5.05x | PASS | stage_fuel 558437007 → 2414909429 (4.32x, limit 5.05x) |
| scale | loops-around-waits build | 1.08x | ≤ 1.25x | PASS | stage_fuel 2937382344 → 3160672944 (1.08x, limit 1.25x) |
| scale | loops-around-values build | 1.12x | ≤ 1.25x | PASS | stage_fuel 1540945151 → 1730554850 (1.12x, limit 1.25x) |
| scale | else-if-past-live-values build | 4.21x | ≤ 5.26x | PASS | lexed_bytes 33832 → 142332 (4.21x, limit 5.26x) |
| scale | live-strings build | 4.21x | ≤ 5.13x | PASS | stage_copied_bytes 4492555 → 18910383 (4.21x, limit 5.13x) |
| scale | partial-drops build | 4.09x | ≤ 5.02x | PASS | stage_fuel 445032440 → 1819559604 (4.09x, limit 5.02x) |
| scale | if-values build | 4.15x | ≤ 5.03x | PASS | stage_fuel 156645437 → 649376851 (4.15x, limit 5.03x) |
| scale | ifs-of-and build | 4.10x | ≤ 5.03x | PASS | stage_fuel 177953539 → 729829364 (4.10x, limit 5.03x) |
| scale | ifs-of-or build | 4.10x | ≤ 5.03x | PASS | stage_fuel 178374393 → 731520655 (4.10x, limit 5.03x) |
| scale | ifs-of-not build | 4.10x | ≤ 5.03x | PASS | stage_fuel 192024877 → 786607176 (4.10x, limit 5.03x) |
| scale | whiles-of-and build | 4.08x | ≤ 5.03x | PASS | stage_copied_bytes 456486 → 1862484 (4.08x, limit 5.03x) |
| scale | if-elses-of-or build | 4.06x | ≤ 5.03x | PASS | stage_fuel 252518277 → 1024758653 (4.06x, limit 5.03x) |
| scale | continues-of-and build | 4.07x | ≤ 5.03x | PASS | stage_copied_bytes 639553 → 2603737 (4.07x, limit 5.03x) |
| scale | dispatch-on-literals build | 4.31x | ≤ 5.09x | PASS | module_bytes 316983 → 1367000 (4.31x, limit 5.09x) |
| scale | dispatch-on-strings build | 4.30x | ≤ 5.08x | PASS | module_bytes 132471 → 569283 (4.30x, limit 5.08x) |
| scale | matches-through-a-reference build | 4.06x | ≤ 5.07x | PASS | lexed_bytes 29442 → 119442 (4.06x, limit 5.07x) |
| scale | closures-in-a-closure build | 4.42x | ≤ 5.08x | PASS | stage_copied_bytes 1067707 → 4720978 (4.42x, limit 5.08x) |
| scale | closures-twenty-deep build | 4.39x | ≤ 5.04x | PASS | stage_copied_bytes 1111042 → 4882832 (4.39x, limit 5.04x) |
| scale | joins-of-comparisons build | 4.16x | ≤ 5.05x | PASS | stage_fuel 626621943 → 2607389348 (4.16x, limit 5.05x) |
| scale | deep-joins-of-comparisons build | 4.55x | ≤ 5.03x | PASS | stage_copied_bytes 7546500 → 34311516 (4.55x, limit 5.03x) |
| scale | depth-of-joins build | 6.64x | ≤ 7.64x | PASS | stage_copied_bytes 4318282 → 28660545 (6.64x, limit 7.64x) |
| scale | closures-with-strings build | 4.25x | ≤ 5.28x | PASS | stage_fuel 385900399 → 1641057937 (4.25x, limit 5.28x) |
| scale | chain-of-structs build | 4.32x | ≤ 5.4x | PASS | lexed_bytes 6447 → 27846 (4.32x, limit 5.40x) |
| scale | chain-of-counted-structs build | 4.29x | ≤ 5.36x | PASS | lexed_bytes 7743 → 33192 (4.29x, limit 5.36x) |
| scale | chain-of-counted-structs build --release | 4.84x | ≤ 5.36x | PASS | stage_copied_bytes 906950 → 4389366 (4.84x, limit 5.36x) |
| scale | chain-of-structs-by-value build | 4.39x | ≤ 5.36x | PASS | module_bytes 4057 → 17809 (4.39x, limit 5.36x) |
| scale | moved-fields build | 4.93x | ≤ 5.35x | PASS | stage_fuel 181315670 → 893212887 (4.93x, limit 5.35x) |
| scale | moved-fields-of-a-local build | 4.95x | ≤ 5.35x | PASS | stage_fuel 177186791 → 876647746 (4.95x, limit 5.35x) |
| scale | doubled-value build | 7.44x | ≤ 9.24x | PASS | allocs 527 → 3921 (7.44x, limit 9.24x) |
| scale | doubled-value-returned build | 7.45x | ≤ 9.2x | PASS | allocs 526 → 3921 (7.45x, limit 9.20x) |
| scale | doubled-value build --release | 2.81x | ≤ 3.08x | PASS | allocs 2271 → 6388 (2.81x, limit 3.08x) |
| scale | list-of-a-doubled-byte build | 7.32x | ≤ 8.05x | PASS | allocs 449 → 3288 (7.32x, limit 8.05x) |
| scale | list-of-a-doubled-byte build --release | 10.16x | ≤ 8.05x | PASS | known superlinear, #3384: allocs 505 → 5133 (10.16x, limit 8.05x) |
| scale | structs-of-lists build --release | 4.08x | ≤ 5.09x | PASS | lexed_bytes 90218 → 367718 (4.08x, limit 5.09x) |
| scale | cloned-structs-of-lists build | 4.20x | ≤ 5.25x | PASS | lexed_bytes 5670 → 23820 (4.20x, limit 5.25x) |
| scale | powers build | 4.04x | ≤ 5x | PASS | stage_copied_bytes 1226420 → 4951194 (4.04x, limit 5.00x) |
| scale | links-of-methods build | 4.06x | ≤ 5x | PASS | stage_copied_bytes 878488 → 3570133 (4.06x, limit 5.00x) |
| scale | minus-signs build | 4.08x | ≤ 5x | PASS | stage_copied_bytes 404318 → 1648624 (4.08x, limit 5.00x) |
| scale | reads-of-references build | 4.10x | ≤ 5x | PASS | stage_copied_bytes 227673 → 933577 (4.10x, limit 5.00x) |
| scale | staircase-match build | 10.04x | ≤ 12.55x | PASS | lexed_bytes 118 → 1185 (10.04x, limit 12.55x) |
| scale | widening-sites check | 6.34x | ≤ 7.5x | PASS | stage_copied_bytes 2197 → 13937 (6.34x, limit 7.50x) |
| scale | doubled-declarations check | 4.40x | ≤ 5.5x | PASS | lexed_bytes 1547 → 6808 (4.40x, limit 5.50x) |
| scale | aliases-top-first check | 4.55x | ≤ 5.27x | PASS | allocs 38030 → 173134 (4.55x, limit 5.27x) |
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
| fmt | hd fmt, 10k lines | 30 ms | ≤ 200 ms | PASS |  |
| fmt | second hd fmt changes nothing | no change | idempotent | PASS |  |
| check-cost | checked run time / unchecked run time | 2.14x | ≤ 1.30x | FAIL | median of 7 interleaved paired ratios; checked 261 ms, unchecked 124 ms |
| dev-speed | geomean dev / optimized | 2.03x | ≤ 4.00x | PASS | fib 1.02x (dev minus optimized 0.10 ms/run), sum 3.25x (dev minus optimized 14.50 ms/run), string-build 3.33x (dev minus optimized 6.20 ms/run), map 2.00x (dev minus optimized 3.53 ms/run), sort 1.56x (dev minus optimized 3.30 ms/run) |
| dev-speed | worst case dev / optimized | 3.33x | ≤ 10.00x | PASS | string-build |
| proptest-perf | property cases per second | 136k/s | ≥ 100k/s | PASS | 6000 extra cases took 44 ms; hd test, median of 3 |
| proptest-perf | time to shrink a known failure | 5.0 ms | ≤ 1000 ms | PASS | seed 7, minimum price 1000, shrink=500 minus shrink=0, median of 3 |
| unit-test-perf | 1,000 unit tests, warm | 43 ms | ≤ 1000 ms | PASS |  |
| unit-test-perf | overhead per unit test | 31 µs | ≤ 1000 µs | PASS | 0 selected: 8.0 ms, 100 tests: 15 ms |
| integration-test-perf | setup per integration test program | 0.9 ms | ≤ 20 ms | PASS | 0, 2, 10: 13.0, 17.0, 23.0 ms. Fitted startup 14.0 ms. |
| integration-test-perf | cost per doc test | 3.2 ms | ≤ 20 ms | PASS | 0, 2, 10: 11.0, 19.0, 44.0 ms. Fitted startup 11.7 ms. |

## Pillar 2

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| resources | script | - | completes | FAIL | num-hd cold exited 101: error: fft/tests/axes.hd:45:16: ambiguous-type: a type argument has several instantiations through its bound; write it explicitly &#124; error: fft/tests/axes.hd:46:16: ambiguous-type: a type argument has several instantiations through its bound; write it explicitly |
| long-session | RSS growth, REPL inputs 100 to 1000 | - | weekly | N/A | scheduled weekly on Sunday at 00 UTC |
| startup | hd --version: wall time | 2.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: CPU time | 0.5 ms | ≤ 20 ms | PASS | CPU per launch including shell overhead, 20 sequential invocations |
| startup | hd --version: peak RSS | 7.4 MB | ≤ 10.0 MB | PASS | peak resident set including shared pages |
| startup | hd check empty.hd, just written: wall time | 8.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: CPU time | 6.0 ms | ≤ 20 ms | PASS | CPU per launch including shell overhead, 20 sequential invocations |
| startup | hd check empty.hd, just written: peak RSS | 34.9 MB | ≤ 10.0 MB | FAIL | peak resident set including shared pages |
| startup | hd check empty.hd, settled: wall time | 8.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: CPU time | 6.5 ms | ≤ 20 ms | PASS | CPU per launch including shell overhead, 20 sequential invocations |
| startup | hd check empty.hd, settled: peak RSS | 35.1 MB | ≤ 10.0 MB | FAIL | peak resident set including shared pages |
| concurrency | same edits, p95 latency at N = 4 vs N = 1 | 1.85x | ≤ 1.50x | FAIL | same edits, 4 logical CPUs, p95 61 ms vs solo 33 ms, 66/s, CPU/completion 28 ms |
| concurrency | same edits, p95 latency at N = 16 vs N = 1 | 5.15x | ≤ 6.00x | PASS | same edits, 4 logical CPUs, p95 170 ms vs solo 33 ms, 94/s, CPU/completion 26 ms |
| concurrency | distinct edits, p95 latency at N = 4 vs N = 1 | 1.94x | ≤ 1.50x | FAIL | distinct edits, 4 logical CPUs, p95 64 ms vs solo 33 ms, 63/s, CPU/completion 33 ms |
| concurrency | distinct edits, p95 latency at N = 16 vs N = 1 | 6.70x | ≤ 6.00x | FAIL | distinct edits, 4 logical CPUs, p95 221 ms vs solo 33 ms, 72/s, CPU/completion 36 ms |
| disk | artifacts per worktree | 14954 B | ≤ 10.0 MB | PASS | 10 files, shared 15384632 B. Four trees: private 59816 B, shared 16418703 B, shared growth 1034071 B |
| disk | toolchain, once per machine | 53.1 MB | recorded, no target | PASS | toolchain files: /home/runner/work/hd-lang/hd-lang/target/dist/hd |
| parallel-speedup | speedup, 50k lines, 4 threads on 2 cores vs 1 | 2.01x | ≥ 1.20x | PASS | by --jobs |
| cache-contention | dependency cache, 8 concurrent fetches: no corruption | intact | no corruption | PASS |  |
| cache-contention | dependency cache, 8 concurrent fetches: fetched once | 360 B | one fetch | PASS | one check 360 pack bytes, 2 connections. Parallel: 2 connections |
| cache-contention | compilation cache, 8 concurrent checks: no corruption | intact | no corruption | PASS |  |
| cache-contention | compilation cache, 8 concurrent checks: modules checked | 9 | one cold check, zero warm | PASS | one cold check: 9.0 modules. Eight warm checks: 0.0. |
| cache-growth | cache size after 100 edits, cap 5 MB | 4.7 MB | ≤ 5.0 MB | PASS | cap set by HD_CACHE_MAX_SIZE |
| io-per-check | source files read, warm check after one edit | 1 | ≤ 1 | PASS | 79 stat'ed; 79 source files; edited src/m039.hd |
| fetch-dedup | connections to the remote, 4 worktrees | 2 | = the first worktree's | PASS | first tree 2 connections, 360 pack bytes. Four trees 360 pack bytes. |

## Pillar 3

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| runtime | binary-trees: Wasmtime / go | 0.44x | ≤ 1.50x | PASS | validated output, median of 3 fresh processes, hd 292 ms, go 669 ms. Sampled 2 of 24 matched workloads. |
| runtime | binary-trees: Wasmtime / rust | 0.40x | ≤ 1.50x | PASS | validated output, median of 3 fresh processes, hd 292 ms, rust 728 ms. Sampled 2 of 24 matched workloads. |
| runtime | awfy-havlak: Wasmtime / go | 0.76x | ≤ 1.50x | PASS | validated output, median of 3 fresh processes, hd 85 ms, go 112 ms. Sampled 2 of 24 matched workloads. |
| runtime | awfy-havlak: Wasmtime / rust | 1.42x | ≤ 1.50x | PASS | validated output, median of 3 fresh processes, hd 85 ms, rust 60 ms. Sampled 2 of 24 matched workloads. |
| allocations | guest allocator calls per iteration | unknown | zero in loops, at most one in a chain | N/A | requires checked audit runtime event counters |
| size-startup-heap | tiny program, release Wasm size | 4974 B | ≤ 2048 B | FAIL | benchmarks: fib 4896 B, sum 4726 B, string-build 7864 B, map 8780 B, sort 11844 B |
| size-startup-heap | tiny program, start to first output | 5.0 ms | ≤ 5.0 ms | PASS | release build, run as hd FILE.cwasm |
| size-startup-heap | peak RSS above baseline, map: hd / Node | noise | ≤ 2.00x | N/A | process RSS above empty program: hd -0.2 MB, Node 14.4 MB. Guest heap unavailable. |
| size-startup-heap | peak RSS above baseline, string-build: hd / Node | 0.00x | ≤ 2.00x | PASS | process RSS above empty program: hd 0.1 MB, Node 20.2 MB. Guest heap unavailable. |
| host-call-overhead | Console println, per call | 1.1 µs | ≤ 1.0 µs | FAIL | 100000 calls including I/O, less baseline; release build, run as hd FILE.cwasm |
| host-call-overhead | Fs read_text!, per call | 3.0 µs | ≤ 10 µs | PASS | 10000 calls including I/O, less baseline; release build, run as hd FILE.cwasm |
| host-call-overhead | serde boundary (list_dir!), per call | 6.9 µs | ≤ 5.0 µs | FAIL | 10000 calls including I/O, less baseline; release build, run as hd FILE.cwasm |
| suspension-overhead | await of a ready value, per await | noise | ≤ 100 ns | N/A | no positive median difference from the empty loop |
| suspension-overhead | all! of two ready tasks, throughput | 22.2M/s | ≥ 1.0M/s | PASS | 90 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | race! of two ready tasks, throughput | 13.3M/s | ≥ 1.0M/s | PASS | 150 ns per iteration; release build, run as hd FILE.cwasm |
| serde-throughput | JSON encode, hd / Node MB/s | 0.39x | ≥ 0.50x | FAIL | 7 paired ratios, p25 0.38x, p75 0.39x; hd 280 MB/s (45488 B document), Node 725 MB/s; HD work 465 ms over 3000 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| serde-throughput | JSON decode, hd / Node MB/s | 0.56x | ≥ 0.50x | PASS | 7 paired ratios, p25 0.56x, p75 0.57x; hd 154 MB/s (45488 B document), Node 272 MB/s; HD work 390 ms over 1380 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | string build, hd / Node MB/s | 6.65x | ≥ 0.50x | PASS | 7 paired ratios, p25 6.54x, p75 6.86x; hd 1505 MB/s (1088890 B document), Node 226 MB/s; HD work 345 ms over 500 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | split, hd / Node MB/s | 2.00x | ≥ 0.50x | PASS | 7 paired ratios, p25 1.99x, p75 2.01x; hd 875 MB/s (1088890 B document), Node 437 MB/s; HD work 463 ms over 390 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | regex find_all, hd / Node MB/s | 1.02x | ≥ 0.50x | PASS | 7 paired ratios, p25 1.00x, p75 1.04x; hd 141 MB/s (1088890 B document), Node 136 MB/s; HD work 479 ms over 65 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| dead-code | Wasm bytes per 1,000 lines | 7864 B | ≤ 10240 B | PASS | 15574 B at 1075 lines, 86361 B at 10076 lines; release build, run as hd FILE.wasm |
| dead-code | no unused std in the program | none | none | PASS | 922 B either way; checked sizes, and import and export names |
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
- [2026-12-18T18](daily/2026-12-18T18.json)
- [2026-12-18T03](daily/2026-12-18T03.json)
- [2026-12-17T18](daily/2026-12-17T18.json)
- [2026-12-17T04](daily/2026-12-17T04.json)
