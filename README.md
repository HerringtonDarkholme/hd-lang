# Daily goal metrics

Finished: 2026-12-27T03:42:55.973Z. Commit: 8ee35679874094bb2e38eb5c2929f836910c5cb8.
Machine: ubuntu-latest, 4 CPUs (Intel(R) Xeon(R) 6975P-C).
Compiler: target/dist/hd.

296 passed, 21 failed, 15 n/a.

Timing movements of 10% or less are flagged as noise, not regressions.

## Changed since the previous run

- edit-latency: p50 check after a body edit: fail 58 ms → pass 42 ms
- edit-latency: p95 check after a body edit: pass 65 ms → pass 44 ms
- edit-latency: p50 check after a signature edit: fail 97 ms → pass 49 ms
- edit-latency: p95 check after a signature edit: pass 134 ms → pass 52 ms
- cold-check: median cold check, 10k lines: fail 6855 ms → fail 2880 ms
- build-latency: num-hd dev cold: pass 19606 ms → pass 4518 ms
- build-latency: num-hd dev warm: pass 14 ms → pass 20 ms
- build-latency: num-hd dev edit: pass 479 ms → pass 272 ms
- test-latency: median edit-then-test: pass 220 ms → pass 109 ms
- pathological: overlapping-from: time at 4x: pass 133 ms → pass 66 ms
- pathological: overlapping-from: peak RSS at 4x: pass 124.6 MB → pass 148.1 MB
- pathological: deep-blocks: peak RSS at 4x: pass 118.9 MB → pass 139.7 MB
- pathological: deep-parens: peak RSS at 4x: pass 118.9 MB → pass 143.1 MB
- pathological: method-chain: time at 4x: pass 47 ms → pass 37 ms
- pathological: method-chain: peak RSS at 4x: pass 119.6 MB → pass 141.5 MB
- pathological: iterator-chain: time at 4x: pass 68 ms → pass 47 ms
- pathological: iterator-chain: peak RSS at 4x: pass 119.0 MB → pass 141.5 MB
- pathological: wide-list-literal: time at 4x: pass 139 ms → pass 86 ms
- pathological: wide-list-literal: peak RSS at 4x: pass 143.1 MB → pass 157.7 MB
- pathological: wide-list-literal: growth exponent: pass 0.93 → n/a noise
- pathological: large-enum-match: time at 4x: pass 53 ms → pass 43 ms
- pathological: large-enum-match: peak RSS at 4x: pass 119.0 MB → pass 143.6 MB
- pathological: deep-generic: peak RSS at 4x: pass 118.5 MB → pass 141.1 MB
- pathological: question-chain: time at 4x: pass 53 ms → pass 43 ms
- pathological: question-chain: peak RSS at 4x: pass 120.1 MB → pass 143.0 MB
- pathological: big-file: time at 4x: pass 511 ms → pass 175 ms
- scale: fn-items check: pass 4.73x → pass 4.04x
- scale: bang-chain check: pass 4.71x → pass 4.05x
- scale: impl-methods check: pass 4.75x → pass 4.07x
- scale: traits-of-one-struct check: pass 4.64x → pass 4.10x
- scale: local-items check: pass 4.56x → pass 4.08x
- scale: struct-chain check: pass 4.67x → pass 4.00x
- scale: struct-chain-values check: pass 4.49x → pass 4.01x
- scale: struct-chain-values build: pass 7.59x → pass 6.59x
- scale: generic-fns check: pass 4.78x → pass 4.08x
- scale: row-chain check: pass 4.75x → pass 4.08x
- scale: row-traits build: pass 4.10x → pass 4.52x
- scale: range-patterns check: pass 4.75x → pass 4.08x
- scale: list-type-nest build: pass 4.05x → pass 4.57x
- scale: generic-nest build: pass 4.96x → pass 4.28x
- scale: module-path-nest fmt: pass 11.35x → pass 10.11x
- fmt: hd fmt, 10k lines: fail 269 ms → pass 37 ms
- check-cost: checked run time / unchecked run time: fail 2.59x → fail 2.25x
- dev-speed: worst case dev / optimized: pass 3.56x → pass 3.96x
- long-session: RSS growth, REPL inputs 100 to 1000: n/a - → pass 6.1 MB
- startup: hd --version: wall time: pass 2.0 ms → pass 3.0 ms
- startup: hd --version: CPU time: pass 1.5 ms → pass 1.0 ms
- startup: hd check empty.hd, just written: wall time: pass 7.0 ms → pass 16 ms
- startup: hd check empty.hd, just written: CPU time: pass 6.0 ms → pass 15 ms
- startup: hd check empty.hd, just written: peak RSS: fail 43.8 MB → fail 82.2 MB
- startup: hd check empty.hd, settled: wall time: pass 7.0 ms → pass 14 ms
- startup: hd check empty.hd, settled: CPU time: pass 5.5 ms → pass 14 ms
- startup: hd check empty.hd, settled: peak RSS: fail 43.7 MB → fail 82.0 MB
- concurrency: same edits, p95 latency at N = 16 vs N = 1: pass 5.71x → pass 5.10x
- concurrency: distinct edits, p95 latency at N = 4 vs N = 1: fail 2.18x → fail 1.88x
- concurrency: distinct edits, p95 latency at N = 16 vs N = 1: fail 7.46x → fail 6.38x
- disk: toolchain, once per machine: pass 56.9 MB → pass 91.3 MB
- cache-growth: cache size after 100 edits, cap 5 MB: fail 31.8 MB → fail 21.3 MB
- proptest-perf: property cases per second: fail 75k/s → pass 111k/s
- proptest-perf: time to shrink a known failure: pass 5.0 ms → pass 4.0 ms
- unit-test-perf: 1,000 unit tests, warm: pass 56 ms → pass 46 ms
- unit-test-perf: overhead per unit test: pass 41 µs → pass 24 µs
- integration-test-perf: setup per integration test program: pass 1.5 ms → pass 1.2 ms
- integration-test-perf: cost per doc test: pass 4.8 ms → pass 3.1 ms
- size-startup-heap: tiny program, start to first output: pass 3.0 ms → fail 13 ms
- size-startup-heap: peak RSS above baseline, string-build: hd / Node: pass 0.12x → pass 0.19x
- host-call-overhead: Console println, per call: fail 3.8 µs → fail 1.1 µs
- host-call-overhead: Fs read_text!, per call: pass 9.7 µs → pass 3.1 µs
- host-call-overhead: serde boundary (list_dir!), per call: fail 20 µs → fail 7.2 µs
- suspension-overhead: all! of two ready tasks, throughput: pass 13.3M/s → pass 23.5M/s
- suspension-overhead: race! of two ready tasks, throughput: pass 8.3M/s → pass 14.3M/s
- serde-throughput: JSON decode, hd / Node MB/s: pass 0.51x → pass 0.57x
- text-throughput: split, hd / Node MB/s: pass 1.69x → pass 2.04x
- text-throughput: regex find_all, hd / Node MB/s: pass 0.98x → pass 1.13x
- long-run-memory: RSS growth after warm-up, 10 min: n/a - → pass 0.0 MB
- conformance: CLI pass rate, known failures excluded: n/a unknown → pass 100.0%

## Pillar 1

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| edit-latency | p50 check after a body edit | 42 ms | ≤ 50 ms | PASS | body edits in order (ms): 42, 42, 43, 41, 41, 42, 42, 42, 42, 44, 42, 43, 45, 43, 43, 41, 41, 41, 42, 41 |
| edit-latency | p95 check after a body edit | 44 ms | ≤ 200 ms | PASS | body edits in order (ms): 42, 42, 43, 41, 41, 42, 42, 42, 42, 44, 42, 43, 45, 43, 43, 41, 41, 41, 42, 41 |
| edit-latency | p50 check after a signature edit | 49 ms | ≤ 50 ms | PASS | signature edits in order (ms): 46, 45, 48, 52, 51, 47, 50, 50, 46, 49, 49, 48, 53, 50, 51, 45, 48, 51, 49, 48 |
| edit-latency | p95 check after a signature edit | 52 ms | ≤ 200 ms | PASS | signature edits in order (ms): 46, 45, 48, 52, 51, 47, 50, 50, 46, 49, 49, 48, 53, 50, 51, 45, 48, 51, 49, 48 |
| cold-check | median cold check, 10k lines | 2880 ms | ≤ 1000 ms | FAIL |  |
| build-latency | num-hd dev cold | 4518 ms | successful completion | PASS | bench executable, two workers, wall time |
| build-latency | num-hd dev warm | 20 ms | successful completion | PASS | bench executable, two workers, wall time |
| build-latency | num-hd dev edit | 272 ms | successful completion | PASS | bench executable, two workers, wall time |
| test-latency | median edit-then-test | 109 ms | ≤ 300 ms | PASS |  |
| test-latency | num-hd dev cold | - | successful completion | FAIL | num-hd dev cold exited 101: error: fft/tests/axes.hd:45:16: ambiguous-type: a type argument has several instantiations through its bound; write it explicitly &#124; error: fft/tests/axes.hd:46:16: ambiguous-type: a type argument has several instantiations through its bound; write it explicitly |
| test-latency | num-hd release cold | - | successful completion | FAIL | num-hd release cold exited 101: error: fft/tests/axes.hd:45:16: ambiguous-type: a type argument has several instantiations through its bound; write it explicitly &#124; error: fft/tests/axes.hd:46:16: ambiguous-type: a type argument has several instantiations through its bound; write it explicitly |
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
| pathological | overlapping-from: time at 4x | 66 ms | ≤ 2000 ms | PASS |  |
| pathological | overlapping-from: peak RSS at 4x | 148.1 MB | ≤ 200.0 MB | PASS |  |
| pathological | overlapping-from: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 52.0 → 66.0 ms, start-up 35.0 ms |
| pathological | deep-blocks: time at 4x | 35 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | deep-blocks: peak RSS at 4x | 139.7 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-blocks: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 36.0 → 35.0 ms, start-up 35.0 ms |
| pathological | deep-parens: time at 4x | 35 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | deep-parens: peak RSS at 4x | 143.1 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-parens: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 34.0 → 35.0 ms, start-up 35.0 ms |
| pathological | method-chain: time at 4x | 37 ms | ≤ 2000 ms | PASS |  |
| pathological | method-chain: peak RSS at 4x | 141.5 MB | ≤ 200.0 MB | PASS |  |
| pathological | method-chain: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 36.0 → 37.0 ms, start-up 35.0 ms |
| pathological | iterator-chain: time at 4x | 47 ms | ≤ 2000 ms | PASS |  |
| pathological | iterator-chain: peak RSS at 4x | 141.5 MB | ≤ 200.0 MB | PASS |  |
| pathological | iterator-chain: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 42.0 → 47.0 ms, start-up 35.0 ms |
| pathological | wide-list-literal: time at 4x | 86 ms | ≤ 2000 ms | PASS |  |
| pathological | wide-list-literal: peak RSS at 4x | 157.7 MB | ≤ 200.0 MB | PASS |  |
| pathological | wide-list-literal: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 59.0 → 86.0 ms, start-up 35.0 ms |
| pathological | large-enum-match: time at 4x | 43 ms | ≤ 2000 ms | PASS |  |
| pathological | large-enum-match: peak RSS at 4x | 143.6 MB | ≤ 200.0 MB | PASS |  |
| pathological | large-enum-match: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 39.0 → 43.0 ms, start-up 35.0 ms |
| pathological | deep-generic: time at 4x | 36 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | deep-generic: peak RSS at 4x | 141.1 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-generic: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 36.0 → 36.0 ms, start-up 35.0 ms |
| pathological | question-chain: time at 4x | 43 ms | ≤ 2000 ms | PASS |  |
| pathological | question-chain: peak RSS at 4x | 143.0 MB | ≤ 200.0 MB | PASS |  |
| pathological | question-chain: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 39.0 → 43.0 ms, start-up 35.0 ms |
| pathological | big-file: time at 4x | 175 ms | ≤ 2000 ms | PASS |  |
| pathological | big-file: peak RSS at 4x | 186.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | big-file: growth exponent | 1.00 | ≤ 1.30 | PASS | 2x→4x; 105.0 → 175.0 ms, start-up 35.0 ms |
| scale | fn-items check | 4.04x | ≤ 5x | PASS | stage_fuel 257658605 → 1042174036 (4.04x, limit 5.00x) |
| scale | fn-items fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | fn-items build | 4.15x | ≤ 5x | PASS | hashes 109168 → 453511 (4.15x, limit 5.00x) |
| scale | bang-chain check | 4.05x | ≤ 5x | PASS | stage_fuel 262004212 → 1061659720 (4.05x, limit 5.00x) |
| scale | bang-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | bang-chain build | 4.14x | ≤ 5x | PASS | hashes 120161 → 497038 (4.14x, limit 5.00x) |
| scale | struct-items check | 4.07x | ≤ 5x | PASS | stage_fuel 198873443 → 808543732 (4.07x, limit 5.00x) |
| scale | struct-items fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | struct-items build | 4.17x | ≤ 5x | PASS | hashes 69293 → 289065 (4.17x, limit 5.00x) |
| scale | enum-items check | 4.11x | ≤ 5x | PASS | stage_fuel 636404139 → 2613055391 (4.11x, limit 5.00x) |
| scale | enum-items fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | enum-items build | 4.08x | ≤ 5x | PASS | hashes 251931 → 1028237 (4.08x, limit 5.00x) |
| scale | trait-items check | 4.01x | ≤ 5x | PASS | stage_copied_bytes 1808414 → 7252654 (4.01x, limit 5.00x) |
| scale | trait-items fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | trait-items build | 4.07x | ≤ 5x | PASS | stage_fuel 2601556577 → 10575512086 (4.07x, limit 5.00x) |
| scale | impl-methods check | 4.07x | ≤ 5x | PASS | stage_fuel 301539894 → 1228656949 (4.07x, limit 5.00x) |
| scale | impl-methods fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | impl-methods build | 4.12x | ≤ 5x | PASS | hashes 153143 → 630370 (4.12x, limit 5.00x) |
| scale | traits-of-one-struct check | 4.10x | ≤ 5x | PASS | stage_fuel 580854205 → 2383939535 (4.10x, limit 5.00x) |
| scale | traits-of-one-struct fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | traits-of-one-struct build | 4.10x | ≤ 5x | PASS | stage_fuel 1990682369 → 8153782743 (4.10x, limit 5.00x) |
| scale | impls-of-one-trait check | 4.09x | ≤ 5x | PASS | stage_fuel 548656803 → 2245319272 (4.09x, limit 5.00x) |
| scale | impls-of-one-trait fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | impls-of-one-trait build | 4.02x | ≤ 5x | PASS | stage_fuel 2986863792 → 12011779427 (4.02x, limit 5.00x) |
| scale | operator-impls check | 4.09x | ≤ 5x | PASS | stage_fuel 709471510 → 2899034457 (4.09x, limit 5.00x) |
| scale | operator-impls fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | operator-impls build | 4.04x | ≤ 5x | PASS | stage_fuel 2330918720 → 9426258036 (4.04x, limit 5.00x) |
| scale | derive-items check | 4.00x | ≤ 5x | PASS | lexed_bytes 41000 → 164000 (4.00x, limit 5.00x) |
| scale | derive-items fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | derive-items build | 4.00x | ≤ 5x | PASS | lexed_bytes 41000 → 164000 (4.00x, limit 5.00x) |
| scale | dyn-values check | 4.08x | ≤ 5x | PASS | stage_fuel 671163325 → 2740405442 (4.08x, limit 5.00x) |
| scale | dyn-values fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | dyn-values build | 4.11x | ≤ 5x | PASS | stage_fuel 5111715808 → 20985204332 (4.11x, limit 5.00x) |
| scale | consts check | 4.01x | ≤ 5x | PASS | stage_copied_bytes 251193 → 1007381 (4.01x, limit 5.00x) |
| scale | consts fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | consts build | 4.20x | ≤ 5x | PASS | hashes 40891 → 171555 (4.20x, limit 5.00x) |
| scale | local-items check | 4.08x | ≤ 5x | PASS | stage_fuel 611915637 → 2495910388 (4.08x, limit 5.00x) |
| scale | local-items fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | local-items build | 4.02x | ≤ 5x | PASS | stage_fuel 2500030649 → 10061429293 (4.02x, limit 5.00x) |
| scale | syntax-items check | 4.00x | ≤ 5x | PASS | lexed_bytes 321000 → 1284000 (4.00x, limit 5.00x) |
| scale | syntax-items fmt | 3.99x | ≤ 10x | PASS | alloc_bytes 643816 → 2569816 (3.99x, limit 10.00x) |
| scale | syntax-items build | 4.00x | ≤ 5x | PASS | lexed_bytes 321000 → 1284000 (4.00x, limit 5.00x) |
| scale | struct-chain check | 4.00x | ≤ 5x | PASS | lexed_bytes 21000 → 84000 (4.00x, limit 5.00x) |
| scale | struct-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | struct-chain-values check | 4.01x | ≤ 5x | PASS | stage_fuel 139686742 → 559450508 (4.01x, limit 5.00x) |
| scale | struct-chain-values fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | struct-chain-values build | 6.59x | ≤ 5x | PASS | known superlinear, #3401: stage_copied_bytes 7424880 → 48925814 (6.59x, limit 5.00x); stage_fuel 2422179526 → 12741804778 (5.26x, limit 5.00x) |
| scale | modules check | 4.13x | ≤ 5x | PASS | hashes 17277 → 71427 (4.13x, limit 5.00x) |
| scale | modules fmt | 4.00x | ≤ 5x | PASS | allocs 21498 → 86002 (4.00x, limit 5.00x) |
| scale | modules build | 4.11x | ≤ 5x | PASS | hashes 173692 → 714431 (4.11x, limit 5.00x) |
| scale | use-names check | 4.63x | ≤ 5x | PASS | stage_fuel 379809376 → 1759817338 (4.63x, limit 5.00x) |
| scale | use-names fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | use-names build | 4.21x | ≤ 5x | PASS | stage_fuel 1277128865 → 5373680442 (4.21x, limit 5.00x) |
| scale | generic-fns check | 4.08x | ≤ 5x | PASS | stage_fuel 389690755 → 1591043482 (4.08x, limit 5.00x) |
| scale | generic-fns fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-fns build | 4.13x | ≤ 5x | PASS | hashes 188989 → 781196 (4.13x, limit 5.00x) |
| scale | generic-params check | 4.00x | ≤ 5x | PASS | lexed_bytes 1800 → 7200 (4.00x, limit 5.00x) |
| scale | generic-params fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-params build | 4.00x | ≤ 5x | PASS | stage_copied_bytes 73511 → 294258 (4.00x, limit 5.00x) |
| scale | param-bounds check | 4.04x | ≤ 5x | PASS | stage_copied_bytes 98038 → 396060 (4.04x, limit 5.00x) |
| scale | param-bounds fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | param-bounds build | 4.63x | ≤ 5x | PASS | hashes 1519 → 7031 (4.63x, limit 5.00x) |
| scale | type-defaults check | 4.02x | ≤ 5x | PASS | stage_copied_bytes 2122502 → 8532886 (4.02x, limit 5.00x) |
| scale | type-defaults fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | type-defaults build | 4.04x | ≤ 5x | PASS | stage_fuel 2915286508 → 11767592242 (4.04x, limit 5.00x) |
| scale | alias-chain check | 8.88x | ≤ 5x | PASS | accepted superlinear, types.limit.type-size: stage_fuel 173207141 → 1538288132 (8.88x, limit 5.00x) |
| scale | alias-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | alias-chain build | 8.19x | ≤ 5x | PASS | accepted superlinear, types.limit.type-size: stage_fuel 202442200 → 1657597972 (8.19x, limit 5.00x) |
| scale | row-chain check | 4.08x | ≤ 5x | PASS | stage_fuel 302966354 → 1236876770 (4.08x, limit 5.00x) |
| scale | row-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | row-chain build | 4.10x | ≤ 5x | PASS | hashes 164162 → 672973 (4.10x, limit 5.00x) |
| scale | row-traits check | 4.07x | ≤ 5x | PASS | stage_copied_bytes 111481 → 453175 (4.07x, limit 5.00x) |
| scale | row-traits fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | row-traits build | 4.52x | ≤ 5x | PASS | hashes 1317 → 5950 (4.52x, limit 5.00x) |
| scale | closures check | 4.03x | ≤ 5x | PASS | stage_copied_bytes 422340 → 1702780 (4.03x, limit 5.00x) |
| scale | closures fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | closures build | 4.19x | ≤ 5x | PASS | hashes 55314 → 231961 (4.19x, limit 5.00x) |
| scale | generic-local-fns check | 4.08x | ≤ 5x | PASS | stage_fuel 309543181 → 1262351803 (4.08x, limit 5.00x) |
| scale | generic-local-fns fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-local-fns build | 4.05x | ≤ 5x | PASS | hashes 182879 → 741332 (4.05x, limit 5.00x) |
| scale | let-statements check | 4.02x | ≤ 5x | PASS | stage_copied_bytes 238743 → 960807 (4.02x, limit 5.00x) |
| scale | let-statements fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | let-statements build | 4.58x | ≤ 5x | PASS | hashes 7180 → 32888 (4.58x, limit 5.00x) |
| scale | matches check | 4.05x | ≤ 5x | PASS | stage_copied_bytes 687335 → 2780537 (4.05x, limit 5.00x) |
| scale | matches fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | matches build | 4.03x | ≤ 5x | PASS | stage_copied_bytes 1959478 → 7899641 (4.03x, limit 5.00x) |
| scale | enum-arms check | 4.02x | ≤ 5x | PASS | stage_copied_bytes 304895 → 1225711 (4.02x, limit 5.00x) |
| scale | enum-arms fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | enum-arms build | 4.34x | ≤ 5x | PASS | hashes 18470 → 80096 (4.34x, limit 5.00x) |
| scale | tuple-patterns check | 4.02x | ≤ 5x | PASS | stage_copied_bytes 366446 → 1472322 (4.02x, limit 5.00x) |
| scale | tuple-patterns fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | tuple-patterns build | 4.25x | ≤ 5x | PASS | hashes 15193 → 64593 (4.25x, limit 5.00x) |
| scale | range-patterns check | 4.08x | ≤ 5x | PASS | stage_fuel 444878400 → 1812964999 (4.08x, limit 5.00x) |
| scale | range-patterns fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | range-patterns build | 4.14x | ≤ 5x | PASS | hashes 110779 → 458536 (4.14x, limit 5.00x) |
| scale | wide-struct check | 4.01x | ≤ 5x | PASS | stage_copied_bytes 262669 → 1054481 (4.01x, limit 5.00x) |
| scale | wide-struct fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | wide-struct build | 4.66x | ≤ 5x | PASS | hashes 7956 → 37112 (4.66x, limit 5.00x) |
| scale | call-args check | 4.12x | ≤ 5x | PASS | stage_copied_bytes 12404 → 51120 (4.12x, limit 5.00x) |
| scale | call-args fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | call-args build | 4.00x | ≤ 5x | PASS | lexed_bytes 400 → 1600 (4.00x, limit 5.00x) |
| scale | binary-chain check | 4.12x | ≤ 5x | PASS | stage_copied_bytes 40055 → 164931 (4.12x, limit 5.00x) |
| scale | binary-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | binary-chain build | 4.45x | ≤ 5x | PASS | stage_fuel 64880968 → 288428707 (4.45x, limit 5.00x) |
| scale | interpolation check | 4.10x | ≤ 5x | PASS | stage_copied_bytes 94685 → 387755 (4.10x, limit 5.00x) |
| scale | interpolation fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | interpolation build | 4.63x | ≤ 5x | PASS | stage_fuel 538075114 → 2492868250 (4.63x, limit 5.00x) |
| scale | list-literal check | 4.09x | ≤ 5x | PASS | stage_fuel 41624505 → 170340750 (4.09x, limit 5.00x) |
| scale | list-literal fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | list-literal build | 4.02x | ≤ 5x | PASS | stage_copied_bytes 360140 → 1448160 (4.02x, limit 5.00x) |
| scale | method-chain check | 4.06x | ≤ 5x | PASS | stage_copied_bytes 71904 → 291652 (4.06x, limit 5.00x) |
| scale | method-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | method-chain build | 4.00x | ≤ 5x | PASS | lexed_bytes 8000 → 32000 (4.00x, limit 5.00x) |
| scale | pipe-chain check | 4.07x | ≤ 5x | PASS | stage_copied_bytes 38199 → 155575 (4.07x, limit 5.00x) |
| scale | pipe-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | pipe-chain build | 4.00x | ≤ 5x | PASS | lexed_bytes 3500 → 14000 (4.00x, limit 5.00x) |
| scale | question-chain check | 4.03x | ≤ 5x | PASS | stage_copied_bytes 184856 → 744168 (4.03x, limit 5.00x) |
| scale | question-chain fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | question-chain build | 4.00x | ≤ 5x | PASS | lexed_bytes 8500 → 34000 (4.00x, limit 5.00x) |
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
| scale | option-nest build | 4.37x | ≤ 5x | PASS | hashes 554 → 2422 (4.37x, limit 5.00x) |
| scale | list-type-nest check | 4.11x | ≤ 5x | PASS | stage_copied_bytes 3796 → 15605 (4.11x, limit 5.00x) |
| scale | list-type-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | list-type-nest build | 4.57x | ≤ 5x | PASS | stage_copied_bytes 1039322 → 4750622 (4.57x, limit 5.00x) |
| scale | generic-nest check | 3.89x | ≤ 5x | PASS | stage_fuel 1183036 → 4599299 (3.89x, limit 5.00x) |
| scale | generic-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-nest build | 4.28x | ≤ 5x | PASS | stage_fuel 14179312 → 60742187 (4.28x, limit 5.00x) |
| scale | paren-nest check | 4.00x | ≤ 5x | PASS | stage_copied_bytes 1752 → 7008 (4.00x, limit 5.00x) |
| scale | paren-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | paren-nest build | 4.08x | ≤ 5x | PASS | stage_fuel 2082567 → 8501797 (4.08x, limit 5.00x) |
| scale | arith-nest check | 4.23x | ≤ 5x | PASS | stage_copied_bytes 4272 → 18051 (4.23x, limit 5.00x) |
| scale | arith-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | arith-nest build | 4.13x | ≤ 5x | PASS | stage_copied_bytes 15026 → 62046 (4.13x, limit 5.00x) |
| scale | bool-nest check | 4.19x | ≤ 5x | PASS | stage_copied_bytes 3208 → 13431 (4.19x, limit 5.00x) |
| scale | bool-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | bool-nest build | 4.16x | ≤ 5x | PASS | stage_copied_bytes 9220 → 38340 (4.16x, limit 5.00x) |
| scale | bit-nest check | 4.29x | ≤ 5x | PASS | stage_copied_bytes 8692 → 37308 (4.29x, limit 5.00x) |
| scale | bit-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | bit-nest build | 4.20x | ≤ 5x | PASS | stage_copied_bytes 24243 → 101748 (4.20x, limit 5.00x) |
| scale | tuple-nest check | 4.18x | ≤ 5x | PASS | stage_copied_bytes 5092 → 21286 (4.18x, limit 5.00x) |
| scale | tuple-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | tuple-nest build | 4.33x | ≤ 5x | PASS | hashes 817 → 3541 (4.33x, limit 5.00x) |
| scale | tuple-nest-string check | 4.18x | ≤ 5x | PASS | stage_copied_bytes 5124 → 21408 (4.18x, limit 5.00x) |
| scale | tuple-nest-string fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | tuple-nest-string build | 4.00x | ≤ 5x | PASS | lexed_bytes 384 → 1536 (4.00x, limit 5.00x) |
| scale | if-expr-nest check | 4.05x | ≤ 5x | PASS | stage_copied_bytes 2921 → 11836 (4.05x, limit 5.00x) |
| scale | if-expr-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | if-expr-nest build | 3.98x | ≤ 5x | PASS | stage_fuel 3105508 → 12352658 (3.98x, limit 5.00x) |
| scale | call-nest check | 3.95x | ≤ 5x | PASS | stage_copied_bytes 1734 → 6852 (3.95x, limit 5.00x) |
| scale | call-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | call-nest build | 2.78x | ≤ 5x | PASS | stage_fuel 5340702 → 14845065 (2.78x, limit 5.00x) |
| scale | index-nest check | 4.22x | ≤ 5x | PASS | stage_copied_bytes 2478 → 10447 (4.22x, limit 5.00x) |
| scale | index-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | index-nest build | 4.07x | ≤ 5x | PASS | stage_copied_bytes 15798 → 64274 (4.07x, limit 5.00x) |
| scale | fn-nest check | 10.74x | ≤ 13.42x | PASS | lexed_bytes 1824 → 19584 (10.74x, limit 13.42x) |
| scale | fn-nest fmt | - | ≤ 13.42x | PASS | no counter reached the floor |
| scale | fn-nest build | 10.74x | ≤ 13.42x | PASS | lexed_bytes 1824 → 19584 (10.74x, limit 13.42x) |
| scale | module-path-nest check | 11.49x | ≤ 14.36x | PASS | lexed_bytes 1231 → 14143 (11.49x, limit 14.36x) |
| scale | module-path-nest fmt | 10.11x | ≤ 28.72x | PASS | alloc_bytes 102691 → 1038437 (10.11x, limit 28.72x) |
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
| fmt | hd fmt, 10k lines | 37 ms | ≤ 200 ms | PASS |  |
| fmt | second hd fmt changes nothing | no change | idempotent | PASS |  |
| check-cost | checked run time / unchecked run time | 2.25x | ≤ 1.30x | FAIL | median of 7 interleaved paired ratios; checked 260 ms, unchecked 115 ms |
| dev-speed | geomean dev / optimized | 2.41x | ≤ 4.00x | PASS | fib 1.01x (dev minus optimized 0.03 ms/run), sum 3.96x (dev minus optimized 14.60 ms/run), string-build 3.79x (dev minus optimized 7.90 ms/run), map 2.85x (dev minus optimized 6.60 ms/run), sort 1.88x (dev minus optimized 5.43 ms/run) |
| dev-speed | worst case dev / optimized | 3.96x | ≤ 10.00x | PASS | sum |
| proptest-perf | property cases per second | 111k/s | ≥ 100k/s | PASS | 6000 extra cases took 54 ms; hd test, median of 3 |
| proptest-perf | time to shrink a known failure | 4.0 ms | ≤ 1000 ms | PASS | seed 7, minimum price 1000, shrink=500 minus shrink=0, median of 3 |
| unit-test-perf | 1,000 unit tests, warm | 46 ms | ≤ 1000 ms | PASS |  |
| unit-test-perf | overhead per unit test | 24 µs | ≤ 1000 µs | PASS | 0 selected: 15 ms, 100 tests: 25 ms |
| integration-test-perf | setup per integration test program | 1.2 ms | ≤ 20 ms | PASS | 0, 2, 10: 21.0, 24.0, 33.0 ms. Fitted startup 21.3 ms. |
| integration-test-perf | cost per doc test | 3.1 ms | ≤ 20 ms | PASS | 0, 2, 10: 22.0, 27.0, 53.0 ms. Fitted startup 21.4 ms. |

## Pillar 2

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| resources | script | - | completes | FAIL | num-hd cold exited 101: error: fft/tests/axes.hd:45:16: ambiguous-type: a type argument has several instantiations through its bound; write it explicitly &#124; error: fft/tests/axes.hd:46:16: ambiguous-type: a type argument has several instantiations through its bound; write it explicitly |
| long-session | RSS growth, REPL inputs 100 to 1000 | 6.1 MB | ≤ 22.0 MB | PASS | peak growth 6.1 MB, retained 6.1 MB, RSS 132.4 MB at input 100, 138.5 MB at input 1000; build per input 281 ms at 50, 190 ms at 1000; 4 KiB pages |
| startup | hd --version: wall time | 3.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: CPU time | 1.0 ms | ≤ 20 ms | PASS | CPU per launch including shell overhead, 20 sequential invocations |
| startup | hd --version: peak RSS | 9.4 MB | ≤ 10.0 MB | PASS | peak resident set including shared pages |
| startup | hd check empty.hd, just written: wall time | 16 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: CPU time | 15 ms | ≤ 20 ms | PASS | CPU per launch including shell overhead, 20 sequential invocations |
| startup | hd check empty.hd, just written: peak RSS | 82.2 MB | ≤ 10.0 MB | FAIL | peak resident set including shared pages |
| startup | hd check empty.hd, settled: wall time | 14 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: CPU time | 14 ms | ≤ 20 ms | PASS | CPU per launch including shell overhead, 20 sequential invocations |
| startup | hd check empty.hd, settled: peak RSS | 82.0 MB | ≤ 10.0 MB | FAIL | peak resident set including shared pages |
| concurrency | same edits, p95 latency at N = 4 vs N = 1 | 1.70x | ≤ 1.50x | FAIL | same edits, 4 logical CPUs, p95 85 ms vs solo 50 ms, 47/s, CPU/completion 45 ms |
| concurrency | same edits, p95 latency at N = 16 vs N = 1 | 5.10x | ≤ 6.00x | PASS | same edits, 4 logical CPUs, p95 255 ms vs solo 50 ms, 63/s, CPU/completion 44 ms |
| concurrency | distinct edits, p95 latency at N = 4 vs N = 1 | 1.88x | ≤ 1.50x | FAIL | distinct edits, 4 logical CPUs, p95 94 ms vs solo 50 ms, 43/s, CPU/completion 58 ms |
| concurrency | distinct edits, p95 latency at N = 16 vs N = 1 | 6.38x | ≤ 6.00x | FAIL | distinct edits, 4 logical CPUs, p95 319 ms vs solo 50 ms, 50/s, CPU/completion 58 ms |
| disk | artifacts per worktree | 17968 B | ≤ 10.0 MB | PASS | 11 files, shared 32351290 B. Four trees: private 71650 B, shared 33381566 B, shared growth 1030276 B |
| disk | toolchain, once per machine | 91.3 MB | recorded, no target | PASS | toolchain files: /home/runner/work/hd-lang/hd-lang/target/dist/hd |
| parallel-speedup | chain dev build, cold, 1 workers | 7378 ms | successful completion | PASS | median of 3, 1.00x vs 1 worker |
| parallel-speedup | chain dev build, warm, 1 workers | 20 ms | successful completion | PASS | median of 3, 1.00x vs 1 worker |
| parallel-speedup | chain dev build, edit, 1 workers | 389 ms | successful completion | PASS | median of 3, 1.00x vs 1 worker |
| parallel-speedup | chain dev build, cold, 2 workers | 5472 ms | successful completion | PASS | median of 3, 1.35x vs 1 worker |
| parallel-speedup | chain dev build, warm, 2 workers | 20 ms | successful completion | PASS | median of 3, 1.00x vs 1 worker |
| parallel-speedup | chain dev build, edit, 2 workers | 371 ms | successful completion | PASS | median of 3, 1.05x vs 1 worker |
| parallel-speedup | chain dev build, cold, 4 workers | 4694 ms | successful completion | PASS | median of 3, 1.57x vs 1 worker |
| parallel-speedup | chain dev build, warm, 4 workers | 20 ms | successful completion | PASS | median of 3, 1.00x vs 1 worker |
| parallel-speedup | chain dev build, edit, 4 workers | 354 ms | successful completion | PASS | median of 3, 1.10x vs 1 worker |
| parallel-speedup | independent dev build, cold, 1 workers | 7500 ms | successful completion | PASS | median of 3, 1.00x vs 1 worker |
| parallel-speedup | independent dev build, warm, 1 workers | 20 ms | successful completion | PASS | median of 3, 1.00x vs 1 worker |
| parallel-speedup | independent dev build, edit, 1 workers | 397 ms | successful completion | PASS | median of 3, 1.00x vs 1 worker |
| parallel-speedup | independent dev build, cold, 2 workers | 5580 ms | successful completion | PASS | median of 3, 1.34x vs 1 worker |
| parallel-speedup | independent dev build, warm, 2 workers | 21 ms | successful completion | PASS | median of 3, 0.95x vs 1 worker |
| parallel-speedup | independent dev build, edit, 2 workers | 383 ms | successful completion | PASS | median of 3, 1.04x vs 1 worker |
| parallel-speedup | independent dev build, cold, 4 workers | 4755 ms | successful completion | PASS | median of 3, 1.58x vs 1 worker |
| parallel-speedup | independent dev build, warm, 4 workers | 20 ms | successful completion | PASS | median of 3, 1.00x vs 1 worker |
| parallel-speedup | independent dev build, edit, 4 workers | 373 ms | successful completion | PASS | median of 3, 1.06x vs 1 worker |
| parallel-speedup | num-hd dev build, cold, 1 workers | 6021 ms | successful completion | PASS | median of 3, 1.00x vs 1 worker |
| parallel-speedup | num-hd dev build, warm, 1 workers | 20 ms | successful completion | PASS | median of 3, 1.00x vs 1 worker |
| parallel-speedup | num-hd dev build, edit, 1 workers | 284 ms | successful completion | PASS | median of 3, 1.00x vs 1 worker |
| parallel-speedup | num-hd dev build, cold, 2 workers | 4511 ms | successful completion | PASS | median of 3, 1.33x vs 1 worker |
| parallel-speedup | num-hd dev build, warm, 2 workers | 20 ms | successful completion | PASS | median of 3, 1.00x vs 1 worker |
| parallel-speedup | num-hd dev build, edit, 2 workers | 271 ms | successful completion | PASS | median of 3, 1.05x vs 1 worker |
| parallel-speedup | num-hd dev build, cold, 4 workers | 4010 ms | successful completion | PASS | median of 3, 1.50x vs 1 worker |
| parallel-speedup | num-hd dev build, warm, 4 workers | 21 ms | successful completion | PASS | median of 3, 0.95x vs 1 worker |
| parallel-speedup | num-hd dev build, edit, 4 workers | 262 ms | successful completion | PASS | median of 3, 1.08x vs 1 worker |
| cache-contention | dependency cache, 8 concurrent fetches: no corruption | intact | no corruption | PASS |  |
| cache-contention | dependency cache, 8 concurrent fetches: fetched once | 360 B | one fetch | PASS | one check 360 pack bytes, 2 connections. Parallel: 2 connections |
| cache-contention | compilation cache, 8 concurrent checks: no corruption | intact | no corruption | PASS |  |
| cache-contention | compilation cache, 8 concurrent checks: modules checked | 9 | one cold check, zero warm | PASS | one cold check: 9.0 modules. Eight warm checks: 0.0. |
| cache-growth | cache size after 100 edits, cap 5 MB | 21.3 MB | ≤ 5.0 MB | FAIL | cap set by HD_CACHE_MAX_SIZE |
| io-per-check | source files read, warm check after one edit | 1 | ≤ 1 | PASS | 79 stat'ed; 79 source files; edited src/m039.hd |
| fetch-dedup | connections to the remote, 4 worktrees | 2 | = the first worktree's | PASS | first tree 2 connections, 361 pack bytes. Four trees 361 pack bytes. |

## Pillar 3

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| runtime | string-build: Wasmtime / go | 1.78x | ≤ 1.50x | FAIL | validated output, median of 3 fresh processes, hd 16 ms, go 9.0 ms. Sampled 2 of 24 matched workloads. |
| runtime | string-build: Wasmtime / rust | 5.33x | ≤ 1.50x | FAIL | validated output, median of 3 fresh processes, hd 16 ms, rust 3.0 ms. Sampled 2 of 24 matched workloads. |
| runtime | brainfuck: Wasmtime / go | 1.43x | ≤ 1.50x | PASS | validated output, median of 3 fresh processes, hd 2052 ms, go 1432 ms. Sampled 2 of 24 matched workloads. |
| runtime | brainfuck: Wasmtime / rust | 1.28x | ≤ 1.50x | PASS | validated output, median of 3 fresh processes, hd 2052 ms, rust 1605 ms. Sampled 2 of 24 matched workloads. |
| allocations | guest allocator calls per iteration | unknown | zero in loops, at most one in a chain | N/A | requires checked audit runtime event counters |
| size-startup-heap | tiny program, release Wasm size | 5052 B | ≤ 2048 B | FAIL | benchmarks: fib 4891 B, sum 4721 B, string-build 7844 B, map 8007 B, sort 11890 B |
| size-startup-heap | tiny program, start to first output | 13 ms | ≤ 5.0 ms | FAIL | release build, run as hd FILE.cwasm |
| size-startup-heap | peak RSS above baseline, map: hd / Node | 0.48x | ≤ 2.00x | PASS | process RSS above empty program: hd 6.9 MB, Node 14.2 MB. Guest heap unavailable. |
| size-startup-heap | peak RSS above baseline, string-build: hd / Node | 0.19x | ≤ 2.00x | PASS | process RSS above empty program: hd 3.8 MB, Node 20.1 MB. Guest heap unavailable. |
| host-call-overhead | Console println, per call | 1.1 µs | ≤ 1.0 µs | FAIL | 100000 calls including I/O, less baseline; release build, run as hd FILE.cwasm |
| host-call-overhead | Fs read_text!, per call | 3.1 µs | ≤ 10 µs | PASS | 10000 calls including I/O, less baseline; release build, run as hd FILE.cwasm |
| host-call-overhead | serde boundary (list_dir!), per call | 7.2 µs | ≤ 5.0 µs | FAIL | 10000 calls including I/O, less baseline; release build, run as hd FILE.cwasm |
| suspension-overhead | await of a ready value, per await | noise | ≤ 100 ns | N/A | no positive median difference from the empty loop |
| suspension-overhead | all! of two ready tasks, throughput | 23.5M/s | ≥ 1.0M/s | PASS | 85 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | race! of two ready tasks, throughput | 14.3M/s | ≥ 1.0M/s | PASS | 140 ns per iteration; release build, run as hd FILE.cwasm |
| serde-throughput | JSON encode, hd / Node MB/s | 0.39x | ≥ 0.50x | FAIL | 7 paired ratios, p25 0.39x, p75 0.39x; hd 279 MB/s (45488 B document), Node 717 MB/s; HD work 392 ms over 2520 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| serde-throughput | JSON decode, hd / Node MB/s | 0.57x | ≥ 0.50x | PASS | 7 paired ratios, p25 0.57x, p75 0.57x; hd 153 MB/s (45488 B document), Node 269 MB/s; HD work 425 ms over 1500 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | string build, hd / Node MB/s | 8.00x | ≥ 0.50x | PASS | 7 paired ratios, p25 7.89x, p75 8.09x; hd 1532 MB/s (1088890 B document), Node 192 MB/s; HD work 427 ms over 630 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | split, hd / Node MB/s | 2.04x | ≥ 0.50x | PASS | 7 paired ratios, p25 2.02x, p75 2.07x; hd 868 MB/s (1088890 B document), Node 423 MB/s; HD work 383 ms over 320 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | regex find_all, hd / Node MB/s | 1.13x | ≥ 0.50x | PASS | 7 paired ratios, p25 1.10x, p75 1.14x; hd 144 MB/s (1088890 B document), Node 128 MB/s; HD work 505 ms over 70 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| dead-code | Wasm bytes per 1,000 lines | 8068 B | ≤ 10240 B | PASS | 15650 B at 1075 lines, 88266 B at 10076 lines; release build, run as hd FILE.wasm |
| dead-code | no unused std in the program | none | none | PASS | 879 B either way; checked sizes, and import and export names |
| long-run-memory | RSS growth after warm-up, 10 min | 0.0 MB | ≤ 10.0 MB | PASS | sampled peak RSS 70.3 MB, 29 samples; 408872000 requests; RSS 70.3 MB after warm-up, 70.3 MB at the end; release build, run as hd FILE.cwasm |

## Correctness gate

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| conformance | node and wasmtime pass rate, known failures excluded | unknown | ≥ 100.0% | N/A | Missing or incomplete CI evidence for this commit |
| conformance | checked pass rate, known failures excluded | unknown | ≥ 100.0% | N/A | Missing or incomplete CI evidence for this commit |
| conformance | optimized pass rate, known failures excluded | unknown | ≥ 100.0% | N/A | Missing or incomplete CI evidence for this commit |
| conformance | checked optimized pass rate, known failures excluded | unknown | ≥ 100.0% | N/A | Missing or incomplete CI evidence for this commit |
| conformance | CLI pass rate, known failures excluded | 100.0% | ≥ 100.0% | PASS | 567 of 567 unlisted passed, 0 known. https://github.com/HerringtonDarkholme/hd-lang/actions/runs/52044928843 (8ee35679874094bb2e38eb5c2929f836910c5cb8) |
| conformance | listed known failures | 0 | ≤ 0 | PASS | KNOWN_FAILURES.tsv |
| incremental-soundness | incremental equals clean, after each edit | 100.0% | ≥ 100.0% | PASS | 20 of 20 runs matched over 16 edits |

## Recent runs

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
- [2026-12-16T21](daily/2026-12-16T21.json)
- [2026-12-16T11](daily/2026-12-16T11.json)
- [2026-12-16T06](daily/2026-12-16T06.json)
- [2026-12-15T17](daily/2026-12-15T17.json)
- [2026-12-15T10](daily/2026-12-15T10.json)
