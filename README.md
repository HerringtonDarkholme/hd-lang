# Daily goal metrics

Finished: 2026-12-01T02:01:35.781Z. Commit: ed141508920a1331c155a8fccfcf22781abbeb81.
Machine: ubuntu-latest, 4 CPUs (AMD EPYC 7763 64-Core Processor).
Compiler: target/dist/hd.

14 passed, 88 failed, 2 n/a.

Timing movements of 10% or less are flagged as noise, not regressions.

## Changed since the previous run

- edit-latency: p50 check after an edit: pass 26 ms → fail -
- edit-latency: p95 check after an edit: pass 38 ms → fail -
- cold-check: median cold check, 10k lines: pass 246 ms → fail -
- test-latency: median edit-then-test: pass 91 ms → fail -
- mistakes: one diagnostic with the expected code: pass 100.0% → fail 0.0%
- mistakes: fix-it makes hd check pass: fail 55.1% → n/a -
- mistakes: largest diagnostic text (bytes / 4): fail 74 tokens → pass 35 tokens
- mistakes: largest diagnostic JSON (bytes / 4): fail 197 tokens → pass 59 tokens
- answer-size: hd doc of a data type: pass 153 B → fail -
- answer-size: one failing hd test, text: pass 318 B → pass 138 B
- answer-size: one failing test, JSON object: pass 139 B → fail -
- answer-size: one diagnostic, JSON object: pass 159 B → pass 233 B
- recheck-precision: modules rechecked, private body edit: pass 1 → fail -
- errors-per-run: semantic: 10 mistakes reported once: pass 10 of 10 → fail 0 of 10
- errors-per-run: mixed: 10 mistakes reported once: pass 10 of 10 → fail 0 of 10
- diag-location: diagnostics on the mistake's line: pass 98.6% → fail 0.0%
- fixit-safety: fix-its that add no error: pass 100.0% → n/a -
- fmt: hd fmt, 10k lines: pass 27 ms → pass 36 ms
- dev-speed: geomean dev / optimized: pass 1.64x → fail -
- dev-speed: worst case dev / optimized: pass 3.04x → fail -
- resources: warm check, 10k lines: CPU time: pass 0.0 ms → fail -
- resources: warm check, 10k lines: peak RSS: pass 24.4 MB → fail -
- resources: check, small, cold: pass 0.10 CPU-s, 61.6 MB → fail -
- resources: check, small, warm: pass 0.00 CPU-s, 22.3 MB → fail -
- resources: test, small, cold: pass 0.55 CPU-s, 128.6 MB → fail -
- resources: test, small, warm: pass 0.01 CPU-s, 41.0 MB → fail -
- resources: build, small, cold: pass 0.44 CPU-s, 109.5 MB → fail -
- resources: build, small, warm: pass 0.00 CPU-s, 22.7 MB → fail -
- resources: check, 10k, cold: pass 0.25 CPU-s, 93.5 MB → fail -
- resources: check, 10k, warm: pass 0.00 CPU-s, 24.4 MB → fail -
- resources: test, 10k, cold: pass 0.90 CPU-s, 169.5 MB → fail -
- resources: test, 10k, warm: pass 0.04 CPU-s, 60.5 MB → fail -
- resources: build, 10k, cold: pass 0.45 CPU-s, 111.4 MB → fail -
- resources: build, 10k, warm: pass 0.00 CPU-s, 22.6 MB → fail -
- resources: check, 50k, cold: pass 0.83 CPU-s, 243.2 MB → fail -
- resources: check, 50k, warm: pass 0.00 CPU-s, 33.8 MB → fail -
- resources: test, 50k, cold: pass 2.42 CPU-s, 397.1 MB → fail -
- resources: test, 50k, warm: pass 0.16 CPU-s, 117.8 MB → fail -
- resources: build, 50k, cold: pass 0.49 CPU-s, 121.1 MB → fail -
- resources: build, 50k, warm: pass 0.00 CPU-s, 30.6 MB → fail -
- startup: hd --version: wall time: pass 4.7 ms → pass 6.6 ms
- startup: hd check empty.hd, just written: wall time: pass 7.8 ms → fail -
- startup: hd check empty.hd, just written: CPU time: pass 0.0 ms → fail -
- startup: hd check empty.hd, settled: wall time: pass 8.2 ms → fail -
- startup: hd check empty.hd, settled: CPU time: pass 0.0 ms → fail -
- concurrency: p95 latency at N = 16 vs N = 1: pass 3.03x → fail -
- concurrency: total CPU growth exponent, N = 1 to 16: pass 0.49 → fail -
- disk: artifacts per worktree: pass 0.0 MB → fail -
- cache-contention: dependency cache, 8 concurrent fetches: no corruption: pass intact → fail -
- cache-contention: compilation cache, 8 concurrent checks: no corruption: pass intact → fail -
- io-per-check: source files read, warm check after one edit: pass 1 → fail -
- fetch-dedup: connections to the remote, 4 worktrees: pass 2 → fail -
- proptest-perf: property cases per second: pass 109k/s → fail -
- proptest-perf: time to shrink a known failure: pass 14 ms → pass 0.7 ms
- unit-test-perf: 1,000 unit tests, warm: pass 53 ms → fail -
- unit-test-perf: overhead per unit test: pass 0.0 ms → fail -
- integration-test-perf: setup per integration test program: pass 4.4 ms → fail -
- integration-test-perf: total time growth in programs: pass 0.768 → fail -
- integration-test-perf: cost per doc test: pass 2.6 ms → fail -
- runtime: geomean hd / Node: pass 0.42x → fail -
- runtime: fib: hd / Node: pass 0.75x → fail -
- runtime: sum: hd / Node: pass 0.12x → fail -
- runtime: string-build: hd / Node: pass 0.52x → fail -
- runtime: map: hd / Node: pass 0.59x → fail -
- runtime: sort: hd / Node: pass 0.44x → fail -
- allocations: counted loop, bytes per iteration: n/a - → fail -
- allocations: list loop, bytes per iteration: n/a - → fail -
- allocations: map loop, bytes per iteration: n/a - → fail -
- allocations: iterator chain, bytes per iteration: n/a - → fail -
- size-startup-heap: tiny program, release Wasm size: n/a - → fail -
- host-call-overhead: Fs read_text!, per call: pass 7.3 µs → fail -
- suspension-overhead: await of a ready value, per await: pass 0.00 ns → fail -
- suspension-overhead: all! of two ready tasks, throughput: pass 16.0M/s → fail -
- suspension-overhead: race! of two ready tasks, throughput: pass 12.5M/s → fail -
- text-throughput: string build, hd / Node MB/s: pass 4.71x → fail -
- text-throughput: split, hd / Node MB/s: pass 2.55x → fail -
- text-throughput: regex find_all, hd / Node MB/s: pass 0.52x → fail -
- long-run-memory: RSS growth after warm-up, 1 min: pass 0.0 MB → fail -
- conformance: listed known failures: fail 1 → pass 0
- incremental-soundness: incremental equals clean, after each edit: pass 100.0% → fail -

## Pillar 1

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| edit-latency | p50 check after an edit | - | ≤ 50 ms | FAIL | the warm-up check exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| edit-latency | p95 check after an edit | - | ≤ 200 ms | FAIL | the warm-up check exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| cold-check | median cold check, 10k lines | - | ≤ 1000 ms | FAIL | cold check 1 exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| test-latency | median edit-then-test | - | ≤ 300 ms | FAIL | the warm-up test exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| mistakes | programs with exactly one diagnostic | 100.0% | ≥ 95.0% | PASS | 69 of 69 |
| mistakes | one diagnostic with the expected code | 0.0% | ≥ 95.0% | FAIL | 0 of 69; first misses: accidental-interpolation, as-cast, assert-without-import, bang-call-in-plain-fn, bang-in-use-list, bound-without-import, braces-in-match-arm, comma-row-separator |
| mistakes | fix-it makes hd check pass | - | ≥ 80.0% | N/A | not supported by this hd: no fix-it field in --format json |
| mistakes | largest diagnostic text (bytes / 4) | 35 tokens | ≤ 60 tokens | PASS | largest: accidental-interpolation; median 35 tokens, 138 B; 69 of 69 within |
| mistakes | largest diagnostic JSON (bytes / 4) | 59 tokens | ≤ 60 tokens | PASS | largest: accidental-interpolation, 233 B; median 59 tokens, 233 B; 69 diagnostics |
| answer-size | hd doc of a data type | - | ≤ 1000 B | FAIL | hd doc failed: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| answer-size | one failing hd test, text | 138 B | ≤ 800 B | PASS |  |
| answer-size | one failing test, JSON object | - | ≤ 400 B | FAIL | no failed test object |
| answer-size | one diagnostic, JSON object | 233 B | ≤ 600 B | PASS |  |
| determinism | inputs with byte-identical output | 8 of 8 | all identical | PASS |  |
| pathological | start-up check | - | succeeds | FAIL | hd check of a one-line program failed: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| scale | warm std cache | - | builds | FAIL | error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| recheck-precision | modules rechecked, private body edit | - | ≤ 1 | FAIL | the warm-up check exited 101: {"kind":"diagnostic","code":null,"severity":"error","message":"std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD","file":null,"line":null,"column":null} &#124; {"kind":"summary","errors":1,"warnings":0,"status":101,"modules_ |
| recheck-precision | modules rechecked, public signature edit | - | ≤ 1 + dependents | FAIL | the warm-up check exited 101: {"kind":"diagnostic","code":null,"severity":"error","message":"std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD","file":null,"line":null,"column":null} &#124; {"kind":"summary","errors":1,"warnings":0,"status":101,"modules_ |
| errors-per-run | semantic: 10 mistakes reported once | 0 of 10 | all, once | FAIL | 0 reported twice or more; 1 on other lines |
| errors-per-run | mixed: 10 mistakes reported once | 0 of 10 | all, once | FAIL | 0 reported twice or more; 1 on other lines |
| diag-location | diagnostics on the mistake's line | 0.0% | ≥ 95.0% | FAIL | 0 of 69; misses: accidental-interpolation@null, as-cast@null, assert-without-import@null, bang-call-in-plain-fn@null, bang-in-use-list@null, bound-without-import@null |
| fixit-safety | fix-its that add no error | - | ≥ 100.0% | N/A | not supported by this hd: no fix-it field in --format json |
| fmt | hd fmt, 10k lines | 36 ms | ≤ 200 ms | PASS |  |
| fmt | second hd fmt changes nothing | no change | idempotent | PASS |  |
| check-cost | checked run time / unchecked run time | - | ≤ 1.30x | FAIL | hd test --release (100 rounds) 1 exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| dev-speed | geomean dev / optimized | - | ≤ 4.00x | FAIL | hd test 1 exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| dev-speed | worst case dev / optimized | - | ≤ 10.00x | FAIL | hd test 1 exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |

## Pillar 2

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| resources | warm check, 10k lines: CPU time | - | ≤ 200 ms | FAIL | the cold run failed: cold hd check exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| resources | warm check, 10k lines: peak RSS | - | ≤ 50.0 MB | FAIL | the cold run failed: cold hd check exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| resources | check, small, cold | - | completes ≤ 30 s | FAIL | cold hd check exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| resources | check, small, warm | - | completes ≤ 30 s | FAIL | skipped: the cold run failed |
| resources | test, small, cold | - | completes ≤ 30 s | FAIL | cold hd test exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| resources | test, small, warm | - | completes ≤ 30 s | FAIL | skipped: the cold run failed |
| resources | build, small, cold | - | completes ≤ 30 s | FAIL | cold hd build exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| resources | build, small, warm | - | completes ≤ 30 s | FAIL | skipped: the cold run failed |
| resources | check, 10k, cold | - | completes ≤ 30 s | FAIL | cold hd check exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| resources | check, 10k, warm | - | completes ≤ 30 s | FAIL | skipped: the cold run failed |
| resources | test, 10k, cold | - | completes ≤ 30 s | FAIL | cold hd test exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| resources | test, 10k, warm | - | completes ≤ 30 s | FAIL | skipped: the cold run failed |
| resources | build, 10k, cold | - | completes ≤ 30 s | FAIL | cold hd build exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| resources | build, 10k, warm | - | completes ≤ 30 s | FAIL | skipped: the cold run failed |
| resources | check, 50k, cold | - | completes ≤ 150 s | FAIL | cold hd check exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| resources | check, 50k, warm | - | completes ≤ 150 s | FAIL | skipped: the cold run failed |
| resources | test, 50k, cold | - | completes ≤ 150 s | FAIL | cold hd test exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| resources | test, 50k, warm | - | completes ≤ 150 s | FAIL | skipped: the cold run failed |
| resources | build, 50k, cold | - | completes ≤ 150 s | FAIL | cold hd build exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| resources | build, 50k, warm | - | completes ≤ 150 s | FAIL | skipped: the cold run failed |
| long-session | RSS growth, REPL inputs 100 to 1000 | 713.4 MB | ≤ 22.0 MB | FAIL | RSS 100.2 MB at input 100, 813.6 MB at input 1000; build per input 133 ms at 50, 1431 ms at 1000; 4 KiB pages |
| startup | hd --version: wall time | 6.6 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: peak RSS | 9.6 MB | ≤ 10.0 MB | PASS |  |
| startup | hd check empty.hd, just written: wall time | - | ≤ 20 ms | FAIL | hd check empty.hd, just written, run 1 exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| startup | hd check empty.hd, just written: CPU time | - | ≤ 20 ms | FAIL | hd check empty.hd, just written, run 1 exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| startup | hd check empty.hd, just written: peak RSS | - | ≤ 10.0 MB | FAIL | hd check empty.hd, just written, run 1 exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| startup | hd check empty.hd, settled: wall time | - | ≤ 20 ms | FAIL | hd check empty.hd, settled, run 1 exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| startup | hd check empty.hd, settled: CPU time | - | ≤ 20 ms | FAIL | hd check empty.hd, settled, run 1 exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| startup | hd check empty.hd, settled: peak RSS | - | ≤ 10.0 MB | FAIL | hd check empty.hd, settled, run 1 exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| concurrency | p95 latency at N = 4 vs N = 1 | - | ≤ 1.50x | FAIL | check 1 of 1 exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| concurrency | p95 latency at N = 16 vs N = 1 | - | ≤ 6.00x | FAIL | check 1 of 1 exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| concurrency | total CPU growth exponent, N = 1 to 16 | - | &lt; 1.00 | FAIL | check 1 of 1 exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| disk | artifacts per worktree | - | ≤ 10.0 MB | FAIL | hd check exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| parallel-speedup | speedup, 50k lines, 4 threads vs 1 | - | ≥ 2.40x | FAIL | the 1-thread check of 50k exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| cache-contention | dependency cache, 8 concurrent fetches: no corruption | - | no corruption | FAIL | the single check 1 of 1 exited 101: hd: fetching hd-metrics.invalid/acme/dep.git@1.0.0 &#124; error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| cache-contention | dependency cache, 8 concurrent fetches: fetched once | - | computed once | FAIL | the single check 1 of 1 exited 101: hd: fetching hd-metrics.invalid/acme/dep.git@1.0.0 &#124; error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| cache-contention | compilation cache, 8 concurrent checks: no corruption | - | no corruption | FAIL | the cache probe's hd check exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| cache-contention | compilation cache, 8 concurrent checks: written once | - | computed once | FAIL | the cache probe's hd check exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| cache-growth | cache size after 100 edits, cap 5 MB | - | ≤ 5.0 MB | FAIL | the cache probe's hd check exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| io-per-check | source files read, warm check after one edit | - | ≤ 1 | FAIL | the cache probe's hd check exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| fetch-dedup | connections to the remote, 4 worktrees | - | = the first worktree's | FAIL | hd check in worktree 1 exited 101: hd: fetching hd-metrics.invalid/acme/dep.git@1.0.0 &#124; error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |

## Pillar 3

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| proptest-perf | property cases per second | - | ≥ 100k/s | FAIL | the property suite (package 1, hd test --seed 7) exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| proptest-perf | time to shrink a known failure | 0.7 ms | ≤ 1000 ms | PASS | shrink=500 minus shrink=0, median of 3; the failure did not name the property |
| unit-test-perf | 1,000 unit tests, warm | - | ≤ 1000 ms | FAIL | the unit tests (package 1, hd test) exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| unit-test-perf | overhead per unit test | - | ≤ 1.0 ms | FAIL | the unit tests (package 1, hd test) exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| integration-test-perf | setup per integration test program | - | ≤ 20 ms | FAIL | the integration tests (package 1, hd test) exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| integration-test-perf | total time growth in programs | - | exponent &lt; 1 (sublinear) | FAIL | the integration tests (package 1, hd test) exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| integration-test-perf | cost per doc test | - | ≤ 20 ms | FAIL | the doc tests (package 1, hd test) exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| runtime | geomean hd / Node | - | ≤ 1.50x | FAIL | 5 of 5 cases not measured |
| runtime | fib: hd / Node | - | ≤ 3.00x | FAIL | hd build --release (runtime-fib) exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| runtime | sum: hd / Node | - | ≤ 3.00x | FAIL | hd build --release (runtime-sum) exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| runtime | string-build: hd / Node | - | ≤ 3.00x | FAIL | hd build --release (runtime-string-build) exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| runtime | map: hd / Node | - | ≤ 3.00x | FAIL | hd build --release (runtime-map) exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| runtime | sort: hd / Node | - | ≤ 3.00x | FAIL | hd build --release (runtime-sort) exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| allocations | counted loop, bytes per iteration | - | 0 allocations (&lt; 1 B/iter) | FAIL | hd build --release (alloc-0-small) exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| allocations | list loop, bytes per iteration | - | 0 allocations (&lt; 1 B/iter) | FAIL | hd build --release (alloc-1-small) exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| allocations | map loop, bytes per iteration | - | 0 allocations (&lt; 1 B/iter) | FAIL | hd build --release (alloc-2-small) exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| allocations | iterator chain, bytes per iteration | - | ≤ 1 allocation (≤ 32 B/iter) | FAIL | hd build --release (alloc-3-small) exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| size-startup-heap | tiny program, release Wasm size | - | ≤ 2048 B | FAIL | hd build --release (size-startup-heap-tiny) exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| host-call-overhead | Console println, per call | - | ≤ 1.0 µs | FAIL | hd build --release (host-call-overhead-println) exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| host-call-overhead | Fs read_text!, per call | - | ≤ 10 µs | FAIL | hd build --release (host-call-overhead-read-text) exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| host-call-overhead | serde boundary (list_dir!), per call | - | ≤ 5.0 µs | FAIL | hd build --release (host-call-overhead-list-dir) exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| suspension-overhead | await of a ready value, per await | - | ≤ 100 ns | FAIL | hd build --release (suspension-overhead-empty) exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| suspension-overhead | all! of two ready tasks, throughput | - | ≥ 1.0M/s | FAIL | hd build --release (suspension-overhead-empty) exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| suspension-overhead | race! of two ready tasks, throughput | - | ≥ 1.0M/s | FAIL | hd build --release (suspension-overhead-empty) exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| serde-throughput | JSON encode, hd / Node MB/s | - | ≥ 0.50x | FAIL | hd build --release (serde-throughput-encode-small) exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| serde-throughput | JSON decode, hd / Node MB/s | - | ≥ 0.50x | FAIL | hd build --release (serde-throughput-decode-small) exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| text-throughput | string build, hd / Node MB/s | - | ≥ 0.50x | FAIL | hd build --release (text-throughput-build-small) exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| text-throughput | split, hd / Node MB/s | - | ≥ 0.50x | FAIL | hd build --release (text-throughput-split-small) exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| text-throughput | regex find_all, hd / Node MB/s | - | ≥ 0.50x | FAIL | hd build --release (text-throughput-regex-small) exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| dead-code | Wasm bytes per 1,000 lines | - | ≤ 10240 B | FAIL | hd build --release (dead-small) exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| dead-code | no unused std in the program | - | none | FAIL | hd build --release (dead-code-std-free) exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |
| long-run-memory | RSS growth after warm-up, 1 min | - | ≤ 10.0 MB | FAIL | hd build --release (long-run-memory-service) exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |

## Correctness gate

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| conformance | pass rate, known failures excluded | 100.0% | ≥ 100.0% | PASS | 9751 of 9751 unlisted cases passed |
| conformance | listed known failures | 0 | ≤ 0 | PASS | KNOWN_FAILURES.tsv |
| incremental-soundness | incremental equals clean, after each edit | - | ≥ 100.0% | FAIL | the cache probe's hd check exited 101: error: std source directory /home/runner/work/hd-lang/hd-lang/target/dist/lib/std is missing; install a complete hd release or set HD_STD |

## Recent runs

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
- [2026-11-18T20](daily/2026-11-18T20.json)
- [2026-11-18T05](daily/2026-11-18T05.json)
- [2026-11-17T21](daily/2026-11-17T21.json)
- [2026-11-17T05](daily/2026-11-17T05.json)
