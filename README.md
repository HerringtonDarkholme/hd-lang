# Daily goal metrics

Finished: 2027-01-02T18:14:21.746Z. Commit: c37b2c97eb30f1dc07caaff89ee2c098d25cadbb.
Machine: ubuntu-latest, 4 CPUs (AMD EPYC 7763 64-Core Processor).
Compiler: target/dist/hd.

508 passed, 15 failed, 20 n/a.

Timing movements of 10% or less are flagged as noise, not regressions.

## Changed since the previous run

- edit-latency: p50 check after a body edit: pass 31 ms → pass 40 ms
- edit-latency: p95 check after a body edit: pass 36 ms → pass 42 ms
- edit-latency: p50 check after a signature edit: pass 36 ms → pass 45 ms
- edit-latency: p95 check after a signature edit: pass 41 ms → pass 48 ms
- cold-check: median cold check, 10k lines: pass 242 ms → pass 328 ms
- build-latency: num-hd dev cold: pass 1743 ms → pass 2383 ms
- build-latency: num-hd dev edit: pass 162 ms → pass 236 ms
- test-latency: median edit-then-test: pass 93 ms → pass 114 ms
- pathological: overlapping-from: time at 4x: pass 53 ms → pass 69 ms
- pathological: deep-blocks: time at 4x: pass 18 ms → pass 24 ms
- pathological: method-chain: time at 4x: pass 25 ms → pass 28 ms
- pathological: iterator-chain: time at 4x: pass 36 ms → pass 41 ms
- pathological: wide-list-literal: time at 4x: pass 52 ms → pass 77 ms
- pathological: wide-list-literal: peak RSS at 4x: pass 82.5 MB → pass 74.1 MB
- pathological: large-enum-match: time at 4x: pass 28 ms → pass 32 ms
- pathological: deep-generic: time at 4x: pass 20 ms → pass 25 ms
- pathological: question-chain: time at 4x: pass 24 ms → pass 30 ms
- pathological: big-file: time at 4x: pass 150 ms → pass 295 ms
- pathological: big-file: growth exponent: pass 0.77 → pass 0.99
- scale: list-type-nest check: pass 4.11x → pass 4.56x
- scale: generic-nest check: pass 3.94x → pass 20.68x
- scale: index-nest check: pass 4.20x → pass 4.86x
- scale: index-nest build: pass 4.15x → pass 9.16x
- scale: module-path-nest fmt: pass 9.87x → pass 7.92x
- scale: generic-aliases-unmet check: pass 5.51x → pass 4.88x
- scale: public-aliases-past-the-depth check: pass 4.26x → pass 4.85x
- scale: users-of-a-growing-struct check: pass 4.29x → pass 4.89x
- scale: chain-of-list-types check: pass 4.61x → pass 6.74x
- scale: doubled-open-literals check: pass 4.57x → pass 5.15x
- scale: doubled-tuple-through-aliases check: pass 4.52x → pass 5.44x
- scale: nest-of-nine-parameters check: pass 5.22x → pass 7.81x
- scale: nested-parentheses check: pass 4.28x → pass 4.82x
- scale: deep-const-inference check: pass 6.67x → pass 10.48x
- scale: prefix-operators check: pass 4.19x → pass 4.72x
- scale: nest-of-tuples check: pass 4.84x → pass 10.41x
- scale: nest-of-referenced-patterns check: pass 4.96x → pass 7.09x
- scale: match-of-two-arms-per-column check: pass 3.44x → pass 4.13x
- scale: deep-outlives check: pass 6.56x → pass 10.38x
- scale: deep-outlives-by-head check: pass 6.91x → pass 8.68x
- scale: deep-outlives-by-argument check: pass 6.86x → pass 6.00x
- scale: conversions-with-deep-outlives check: pass 6.14x → pass 9.70x
- scale: inputs-of-a-function-value build: pass 5.51x → pass 6.37x
- scale: copied-inputs-of-a-function-value build: pass 5.52x → pass 6.08x
- scale: copies-of-inputs build: pass 6.33x → pass 7.38x
- scale: waits-under-two-loops build: pass 4.39x → pass 4.95x
- scale: waits-under-twenty-loops build: pass 4.36x → pass 4.86x
- scale: doubled-value build --release: pass 2.97x → pass 2.61x
- scale: list-of-a-doubled-byte build: pass 7.45x → pass 6.44x
- scale: list-of-a-doubled-byte build --release: pass 10.79x → pass 6.94x
- scale: widening-sites check: pass 6.43x → pass 9.78x
- fixit-safety: fix-its that add no error: pass 100.0% → fail 97.9%
- fmt: hd fmt, 10k lines: pass 29 ms → pass 24 ms
- startup: hd --version: peak RSS: pass 5.5 MB → pass 4.4 MB
- startup: hd check empty.hd, just written: wall time: pass 7.0 ms → pass 5.0 ms
- startup: hd check empty.hd, just written: CPU time: pass 5.5 ms → pass 4.0 ms
- startup: hd check empty.hd, just written: peak RSS: fail 23.8 MB → fail 46.0 MB
- startup: hd check empty.hd, settled: wall time: pass 6.0 ms → pass 5.0 ms
- startup: hd check empty.hd, settled: CPU time: pass 5.5 ms → pass 4.5 ms
- startup: hd check empty.hd, settled: peak RSS: fail 23.7 MB → fail 46.1 MB
- concurrency: same edits, p95 latency at N = 16 vs N = 1: pass 4.76x → pass 5.39x
- disk: toolchain, once per machine: pass 42.1 MB → pass 8.4 MB
- proptest-perf: property cases per second: pass 222k/s → pass 115k/s
- unit-test-perf: 1,000 unit tests, warm: pass 116 ms → pass 103 ms
- integration-test-perf: setup per integration test program: pass 0.9 ms → pass 1.0 ms
- size-startup-heap: peak RSS above baseline, string-build: hd / Node: pass 0.16x → pass 0.14x
- host-call-overhead: serde boundary (list_dir!), per call: fail 11 µs → fail 13 µs
- suspension-overhead: all! of two ready tasks, throughput: pass 40.0M/s → pass 28.6M/s
- suspension-overhead: race! of two ready tasks, throughput: pass 30.8M/s → pass 22.2M/s

## Pillar 1

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| edit-latency | p50 check after a body edit | 40 ms | ≤ 50 ms | PASS | body edits in order (ms): 41, 40, 40, 42, 40, 40, 40, 41, 40, 39, 40, 42, 40, 40, 40, 80, 40, 40, 41, 42 |
| edit-latency | p95 check after a body edit | 42 ms | ≤ 200 ms | PASS | body edits in order (ms): 41, 40, 40, 42, 40, 40, 40, 41, 40, 39, 40, 42, 40, 40, 40, 80, 40, 40, 41, 42 |
| edit-latency | p50 check after a signature edit | 45 ms | ≤ 50 ms | PASS | signature edits in order (ms): 46, 45, 42, 45, 46, 43, 43, 47, 47, 46, 46, 44, 45, 46, 48, 43, 44, 52, 44, 46 |
| edit-latency | p95 check after a signature edit | 48 ms | ≤ 200 ms | PASS | signature edits in order (ms): 46, 45, 42, 45, 46, 43, 43, 47, 47, 46, 46, 44, 45, 46, 48, 43, 44, 52, 44, 46 |
| cold-check | median cold check, 10k lines | 328 ms | ≤ 1000 ms | PASS |  |
| build-latency | num-hd dev cold | 2383 ms | successful completion | PASS | bench executable, two workers, wall time |
| build-latency | num-hd dev warm | 13 ms | successful completion | PASS | bench executable, two workers, wall time Timing change ≤10%: noise. |
| build-latency | num-hd dev edit | 236 ms | successful completion | PASS | bench executable, two workers, wall time |
| test-latency | median edit-then-test | 114 ms | ≤ 300 ms | PASS |  |
| test-latency | num-hd dev cold | - | successful completion | FAIL | num-hd dev cold exited 101: error: fft/tests/axes.hd:45:16: ambiguous-type: a type argument has several instantiations through its bound; write it explicitly &#124; error: fft/tests/axes.hd:46:16: ambiguous-type: a type argument has several instantiations through its bound; write it explicitly |
| mistakes | programs with exactly one diagnostic | 100.0% | ≥ 95.0% | PASS | 67 of 67 |
| mistakes | one diagnostic with the expected code | 100.0% | ≥ 95.0% | PASS | 67 of 67 |
| mistakes | fix-it makes hd check pass | 52.2% | ≥ 80.0% | FAIL | 35 of 67 resolved; offer coverage 53.7% (36), first repair success 97.2% |
| mistakes | largest diagnostic text | 293 B | ≤ 240 B | FAIL | p50 143 B, p95 263 B, 3.44 first repairs/kB across 67 responses |
| mistakes | largest diagnostic JSON per program | 765 B | ≤ 240 B | FAIL | p50 303 B, p95 705 B, 1.58 first repairs/kB across 67 responses |
| answer-size | hd doc of a data type | 125 B | ≤ 1000 B | PASS |  |
| answer-size | hd doc of a payload enum | 167 B | ≤ 1000 B | PASS |  |
| answer-size | one failing hd test, text | 319 B | ≤ 800 B | PASS |  |
| answer-size | one failing test, JSON object | 139 B | ≤ 400 B | PASS |  |
| answer-size | one diagnostic, JSON object | 159 B | ≤ 600 B | PASS |  |
| determinism | inputs with byte-identical output | 8 of 8 | all identical | PASS |  |
| pathological | overlapping-from: time at 4x | 69 ms | ≤ 2000 ms | PASS |  |
| pathological | overlapping-from: peak RSS at 4x | 66.7 MB | ≤ 200.0 MB | PASS |  |
| pathological | overlapping-from: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 49.0 → 69.0 ms, start-up 23.0 ms |
| pathological | deep-blocks: time at 4x | 24 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-blocks: peak RSS at 4x | 58.8 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-blocks: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 23.0 → 24.0 ms, start-up 23.0 ms |
| pathological | deep-parens: time at 4x | 23 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | deep-parens: peak RSS at 4x | 58.4 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-parens: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 23.0 → 23.0 ms, start-up 23.0 ms |
| pathological | method-chain: time at 4x | 28 ms | ≤ 2000 ms | PASS |  |
| pathological | method-chain: peak RSS at 4x | 59.2 MB | ≤ 200.0 MB | PASS |  |
| pathological | method-chain: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 26.0 → 28.0 ms, start-up 23.0 ms |
| pathological | iterator-chain: time at 4x | 41 ms | ≤ 2000 ms | PASS |  |
| pathological | iterator-chain: peak RSS at 4x | 61.2 MB | ≤ 200.0 MB | PASS |  |
| pathological | iterator-chain: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 34.0 → 41.0 ms, start-up 23.0 ms |
| pathological | wide-list-literal: time at 4x | 77 ms | ≤ 2000 ms | PASS |  |
| pathological | wide-list-literal: peak RSS at 4x | 74.1 MB | ≤ 200.0 MB | PASS |  |
| pathological | wide-list-literal: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 52.0 → 77.0 ms, start-up 23.0 ms |
| pathological | large-enum-match: time at 4x | 32 ms | ≤ 2000 ms | PASS |  |
| pathological | large-enum-match: peak RSS at 4x | 61.4 MB | ≤ 200.0 MB | PASS |  |
| pathological | large-enum-match: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 28.0 → 32.0 ms, start-up 23.0 ms |
| pathological | deep-generic: time at 4x | 25 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-generic: peak RSS at 4x | 58.5 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-generic: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 24.0 → 25.0 ms, start-up 23.0 ms |
| pathological | question-chain: time at 4x | 30 ms | ≤ 2000 ms | PASS |  |
| pathological | question-chain: peak RSS at 4x | 60.7 MB | ≤ 200.0 MB | PASS |  |
| pathological | question-chain: growth exponent | noise | ≤ 1.3 | N/A | 2x→4x; 27.0 → 30.0 ms, start-up 23.0 ms |
| pathological | big-file: time at 4x | 295 ms | ≤ 2000 ms | PASS |  |
| pathological | big-file: peak RSS at 4x | 108.7 MB | ≤ 200.0 MB | PASS |  |
| pathological | big-file: growth exponent | 0.99 | ≤ 1.30 | PASS | 2x→4x; 160.0 → 295.0 ms, start-up 23.0 ms |
| scale | fn-items check | 4.03x | ≤ 5x | PASS | stage_copied_bytes 432170 → 1742559 (4.03x, limit 5.00x) |
| scale | fn-items fmt | 3.99x | ≤ 5x | PASS | stage_fuel 65509195 → 261501373 (3.99x, limit 5.00x) |
| scale | fn-items build | 4.03x | ≤ 5x | PASS | stage_fuel 1507130719 → 6080888856 (4.03x, limit 5.00x) |
| scale | bang-chain check | 4.02x | ≤ 5x | PASS | stage_copied_bytes 419814 → 1687277 (4.02x, limit 5.00x) |
| scale | bang-chain fmt | 4.00x | ≤ 5x | PASS | stage_fuel 59329684 → 237042146 (4.00x, limit 5.00x) |
| scale | bang-chain build | 4.02x | ≤ 5x | PASS | stage_fuel 2215596975 → 8904676529 (4.02x, limit 5.00x) |
| scale | struct-items check | 4.12x | ≤ 5x | PASS | stage_copied_bytes 234826 → 967433 (4.12x, limit 5.00x) |
| scale | struct-items fmt | 4.00x | ≤ 5x | PASS | stage_fuel 86559550 → 345843100 (4.00x, limit 5.00x) |
| scale | struct-items build | 4.15x | ≤ 5x | PASS | stage_copied_bytes 1154448 → 4789040 (4.15x, limit 5.00x) |
| scale | enum-items check | 4.09x | ≤ 5x | PASS | stage_fuel 718205825 → 2935066709 (4.09x, limit 5.00x) |
| scale | enum-items fmt | 4.00x | ≤ 5x | PASS | stage_fuel 226480220 → 905310953 (4.00x, limit 5.00x) |
| scale | enum-items build | 4.12x | ≤ 5x | PASS | stage_copied_bytes 6201465 → 25524758 (4.12x, limit 5.00x) |
| scale | trait-items check | 4.02x | ≤ 5x | PASS | stage_copied_bytes 1444631 → 5811535 (4.02x, limit 5.00x) |
| scale | trait-items fmt | 4.00x | ≤ 5x | PASS | stage_fuel 162288555 → 648448275 (4.00x, limit 5.00x) |
| scale | trait-items build | 4.06x | ≤ 5x | PASS | stage_fuel 3128950298 → 12716750854 (4.06x, limit 5.00x) |
| scale | impl-methods check | 4.03x | ≤ 5x | PASS | stage_copied_bytes 540903 → 2180533 (4.03x, limit 5.00x) |
| scale | impl-methods fmt | 4.00x | ≤ 5x | PASS | stage_fuel 81353582 → 325104914 (4.00x, limit 5.00x) |
| scale | impl-methods build | 4.03x | ≤ 5x | PASS | stage_copied_bytes 4190812 → 16868389 (4.03x, limit 5.00x) |
| scale | traits-of-one-struct check | 4.08x | ≤ 5x | PASS | stage_fuel 652440609 → 2664708148 (4.08x, limit 5.00x) |
| scale | traits-of-one-struct fmt | 3.99x | ≤ 5x | PASS | stage_fuel 113900483 → 455027229 (3.99x, limit 5.00x) |
| scale | traits-of-one-struct build | 4.09x | ≤ 5x | PASS | stage_fuel 2420975284 → 9892545428 (4.09x, limit 5.00x) |
| scale | impls-of-one-trait check | 4.07x | ≤ 5x | PASS | stage_fuel 654244231 → 2665957308 (4.07x, limit 5.00x) |
| scale | impls-of-one-trait fmt | 4.00x | ≤ 5x | PASS | stage_fuel 118831575 → 474975748 (4.00x, limit 5.00x) |
| scale | impls-of-one-trait build | 4.08x | ≤ 5x | PASS | stage_copied_bytes 8906497 → 36330472 (4.08x, limit 5.00x) |
| scale | operator-impls check | 4.04x | ≤ 5x | PASS | stage_copied_bytes 1277716 → 5160890 (4.04x, limit 5.00x) |
| scale | operator-impls fmt | 4.00x | ≤ 5x | PASS | stage_fuel 185955069 → 743129919 (4.00x, limit 5.00x) |
| scale | operator-impls build | 4.04x | ≤ 5x | PASS | stage_fuel 2898314351 → 11707984906 (4.04x, limit 5.00x) |
| scale | derive-items check | 4.00x | ≤ 5x | PASS | stage_bodies 1750 → 7000 (4.00x, limit 5.00x) |
| scale | derive-items fmt | 4.00x | ≤ 5x | PASS | stage_fuel 91519962 → 365643830 (4.00x, limit 5.00x) |
| scale | derive-items build | 4.00x | ≤ 5x | PASS | stage_bodies 1750 → 7000 (4.00x, limit 5.00x) |
| scale | dyn-values check | 4.06x | ≤ 5x | PASS | stage_fuel 802328138 → 3259674944 (4.06x, limit 5.00x) |
| scale | dyn-values fmt | 4.00x | ≤ 5x | PASS | stage_fuel 128516278 → 513488366 (4.00x, limit 5.00x) |
| scale | dyn-values build | 4.17x | ≤ 5x | PASS | stage_copied_bytes 7981089 → 33292863 (4.17x, limit 5.00x) |
| scale | consts check | 4.08x | ≤ 5x | PASS | stage_copied_bytes 135024 → 550503 (4.08x, limit 5.00x) |
| scale | consts fmt | 4.00x | ≤ 5x | PASS | stage_fuel 34931339 → 139772806 (4.00x, limit 5.00x) |
| scale | consts build | 4.07x | ≤ 5x | PASS | stage_fuel 418320946 → 1700893408 (4.07x, limit 5.00x) |
| scale | local-items check | 4.05x | ≤ 5x | PASS | stage_fuel 694871501 → 2813264656 (4.05x, limit 5.00x) |
| scale | local-items fmt | 4.00x | ≤ 5x | PASS | stage_fuel 174286841 → 696451369 (4.00x, limit 5.00x) |
| scale | local-items build | 4.26x | ≤ 5x | PASS | stage_copied_bytes 5764476 → 24537256 (4.26x, limit 5.00x) |
| scale | syntax-items check | 4.00x | ≤ 5x | PASS | stage_bodies 2601 → 10401 (4.00x, limit 5.00x) |
| scale | syntax-items fmt | 4.00x | ≤ 5x | PASS | stage_fuel 606012876 → 2422901155 (4.00x, limit 5.00x) |
| scale | syntax-items build | 4.02x | ≤ 5x | PASS | stage_copied_bytes 31198111 → 125407011 (4.02x, limit 5.00x) |
| scale | struct-chain check | 4.15x | ≤ 5x | PASS | stage_fuel 128646549 → 534130997 (4.15x, limit 5.00x) |
| scale | struct-chain fmt | 3.99x | ≤ 5x | PASS | stage_fuel 26018809 → 103908657 (3.99x, limit 5.00x) |
| scale | struct-chain-values check | 4.01x | ≤ 5x | PASS | stage_copied_bytes 212830 → 853287 (4.01x, limit 5.00x) |
| scale | struct-chain-values fmt | 4.00x | ≤ 5x | PASS | stage_fuel 30549284 → 122053550 (4.00x, limit 5.00x) |
| scale | struct-chain-values build | 4.02x | ≤ 5x | PASS | stage_copies 2784 → 11184 (4.02x, limit 5.00x) |
| scale | modules check | 4.02x | ≤ 5x | PASS | stage_fuel 1775406971 → 7133050578 (4.02x, limit 5.00x) |
| scale | modules fmt | 4.00x | ≤ 5x | PASS | stage_fuel 134545403 → 538398210 (4.00x, limit 5.00x) |
| scale | modules build | 4.04x | ≤ 5x | PASS | stage_fuel 3165448169 → 12783835928 (4.04x, limit 5.00x) |
| scale | use-names check | 4.02x | ≤ 5x | PASS | stage_copied_bytes 643474 → 2586323 (4.02x, limit 5.00x) |
| scale | use-names fmt | 3.99x | ≤ 5x | PASS | stage_fuel 77990893 → 311521669 (3.99x, limit 5.00x) |
| scale | use-names build | 4.02x | ≤ 5x | PASS | stage_fuel 1611575716 → 6486380291 (4.02x, limit 5.00x) |
| scale | generic-fns check | 4.03x | ≤ 5x | PASS | stage_copied_bytes 555920 → 2242648 (4.03x, limit 5.00x) |
| scale | generic-fns fmt | 3.99x | ≤ 5x | PASS | stage_fuel 113747683 → 454314595 (3.99x, limit 5.00x) |
| scale | generic-fns build | 4.03x | ≤ 5x | PASS | stage_fuel 2876080851 → 11594692875 (4.03x, limit 5.00x) |
| scale | generic-params check | 4.00x | ≤ 5x | PASS | lexed_bytes 1800 → 7200 (4.00x, limit 5.00x) |
| scale | generic-params fmt | 3.95x | ≤ 4.97x | PASS | stage_fuel 3614264 → 14271068 (3.95x, limit 4.97x) |
| scale | generic-params build | 4.00x | ≤ 5x | PASS | lexed_bytes 1800 → 7200 (4.00x, limit 5.00x) |
| scale | param-bounds check | 4.35x | ≤ 5x | PASS | stage_fuel 57328742 → 249542772 (4.35x, limit 5.00x) |
| scale | param-bounds fmt | 3.98x | ≤ 5x | PASS | stage_fuel 13691947 → 54457795 (3.98x, limit 5.00x) |
| scale | param-bounds build | 4.01x | ≤ 5x | PASS | stage_copied_bytes 278639 → 1116217 (4.01x, limit 5.00x) |
| scale | type-defaults check | 4.04x | ≤ 5x | PASS | stage_copied_bytes 1564008 → 6312616 (4.04x, limit 5.00x) |
| scale | type-defaults fmt | 4.00x | ≤ 5x | PASS | stage_fuel 223386474 → 892753780 (4.00x, limit 5.00x) |
| scale | type-defaults build | 4.04x | ≤ 5x | PASS | stage_copied_bytes 8458707 → 34166703 (4.04x, limit 5.00x) |
| scale | alias-chain check | 9.38x | ≤ 5x | PASS | accepted superlinear, types.limit.type-size: stage_fuel 199658318 → 1872724482 (9.38x, limit 5.00x) |
| scale | alias-chain fmt | 4.00x | ≤ 5x | PASS | stage_fuel 23034869 → 92030528 (4.00x, limit 5.00x) |
| scale | alias-chain build | 8.27x | ≤ 5x | PASS | accepted superlinear, types.limit.type-size: stage_fuel 241072938 → 1994081269 (8.27x, limit 5.00x) |
| scale | row-chain check | 4.01x | ≤ 5x | PASS | stage_copied_bytes 537269 → 2155769 (4.01x, limit 5.00x) |
| scale | row-chain fmt | 4.00x | ≤ 5x | PASS | stage_fuel 79480514 → 317582720 (4.00x, limit 5.00x) |
| scale | row-chain build | 4.13x | ≤ 5x | PASS | stage_copied_bytes 4728183 → 19508339 (4.13x, limit 5.00x) |
| scale | row-traits check | 4.17x | ≤ 5x | PASS | stage_fuel 78405964 → 327209179 (4.17x, limit 5.00x) |
| scale | row-traits fmt | 3.98x | ≤ 5x | PASS | stage_fuel 16796899 → 66896397 (3.98x, limit 5.00x) |
| scale | row-traits build | 4.01x | ≤ 5x | PASS | stage_copied_bytes 274003 → 1098877 (4.01x, limit 5.00x) |
| scale | closures check | 4.28x | ≤ 5x | PASS | stage_copied_bytes 149522 → 640426 (4.28x, limit 5.00x) |
| scale | closures fmt | 4.00x | ≤ 5x | PASS | stage_fuel 74885998 → 299197972 (4.00x, limit 5.00x) |
| scale | closures build | 4.51x | ≤ 5x | PASS | stage_copied_bytes 1486651 → 6706995 (4.51x, limit 5.00x) |
| scale | generic-local-fns check | 4.16x | ≤ 5x | PASS | stage_copied_bytes 259684 → 1080442 (4.16x, limit 5.00x) |
| scale | generic-local-fns fmt | 4.00x | ≤ 5x | PASS | stage_fuel 110533549 → 441714211 (4.00x, limit 5.00x) |
| scale | generic-local-fns build | 4.32x | ≤ 5x | PASS | stage_copied_bytes 3872699 → 16743059 (4.32x, limit 5.00x) |
| scale | let-statements check | 4.27x | ≤ 5x | PASS | stage_copied_bytes 93076 → 397573 (4.27x, limit 5.00x) |
| scale | let-statements fmt | 4.00x | ≤ 5x | PASS | stage_fuel 41500917 → 165824895 (4.00x, limit 5.00x) |
| scale | let-statements build | 4.32x | ≤ 5x | PASS | stage_copied_bytes 271192 → 1171786 (4.32x, limit 5.00x) |
| scale | matches check | 4.32x | ≤ 5x | PASS | stage_copied_bytes 289592 → 1252171 (4.32x, limit 5.00x) |
| scale | matches fmt | 4.00x | ≤ 5x | PASS | stage_fuel 113786686 → 454733594 (4.00x, limit 5.00x) |
| scale | matches build | 4.42x | ≤ 5x | PASS | stage_copied_bytes 1067097 → 4711334 (4.42x, limit 5.00x) |
| scale | enum-arms check | 4.25x | ≤ 5x | PASS | stage_copied_bytes 125142 → 532157 (4.25x, limit 5.00x) |
| scale | enum-arms fmt | 4.00x | ≤ 5x | PASS | stage_fuel 53376071 → 213278624 (4.00x, limit 5.00x) |
| scale | enum-arms build | 4.27x | ≤ 5x | PASS | stage_copied_bytes 524993 → 2241424 (4.27x, limit 5.00x) |
| scale | tuple-patterns check | 4.43x | ≤ 5x | PASS | stage_copied_bytes 156242 → 692295 (4.43x, limit 5.00x) |
| scale | tuple-patterns fmt | 4.00x | ≤ 5x | PASS | stage_fuel 59752282 → 238732115 (4.00x, limit 5.00x) |
| scale | tuple-patterns build | 4.56x | ≤ 5x | PASS | stage_copied_bytes 507600 → 2315887 (4.56x, limit 5.00x) |
| scale | range-patterns check | 4.05x | ≤ 5x | PASS | stage_copied_bytes 691383 → 2800951 (4.05x, limit 5.00x) |
| scale | range-patterns fmt | 4.00x | ≤ 5x | PASS | stage_fuel 134755899 → 538533717 (4.00x, limit 5.00x) |
| scale | range-patterns build | 4.04x | ≤ 5x | PASS | stage_fuel 2308092386 → 9335880242 (4.04x, limit 5.00x) |
| scale | wide-struct check | 4.14x | ≤ 5x | PASS | stage_copied_bytes 92449 → 382503 (4.14x, limit 5.00x) |
| scale | wide-struct fmt | 4.00x | ≤ 5x | PASS | stage_fuel 45746453 → 182966277 (4.00x, limit 5.00x) |
| scale | wide-struct build | 4.23x | ≤ 5x | PASS | stage_copied_bytes 356740 → 1510620 (4.23x, limit 5.00x) |
| scale | call-args check | 4.12x | ≤ 5x | PASS | stage_copied_bytes 5294 → 21790 (4.12x, limit 5.00x) |
| scale | call-args fmt | 3.96x | ≤ 4.97x | PASS | stage_fuel 1825016 → 7231749 (3.96x, limit 4.97x) |
| scale | call-args build | 4.00x | ≤ 5x | PASS | lexed_bytes 400 → 1600 (4.00x, limit 5.00x) |
| scale | binary-chain check | 4.13x | ≤ 5x | PASS | stage_copied_bytes 15813 → 65313 (4.13x, limit 5.00x) |
| scale | binary-chain fmt | 3.95x | ≤ 4.99x | PASS | stage_fuel 7076378 → 27941028 (3.95x, limit 4.99x) |
| scale | binary-chain build | 4.16x | ≤ 5x | PASS | stage_copied_bytes 59883 → 248883 (4.16x, limit 5.00x) |
| scale | interpolation check | 4.34x | ≤ 5x | PASS | stage_copied_bytes 84279 → 365569 (4.34x, limit 5.00x) |
| scale | interpolation fmt | 4.05x | ≤ 5x | PASS | stage_fuel 419109 → 1698330 (4.05x, limit 5.00x) |
| scale | interpolation build | 4.46x | ≤ 5x | PASS | stage_fuel 667699498 → 2978216015 (4.46x, limit 5.00x) |
| scale | list-literal check | 4.13x | ≤ 5x | PASS | stage_copied_bytes 37877 → 156305 (4.13x, limit 5.00x) |
| scale | list-literal fmt | 4.01x | ≤ 5x | PASS | stage_fuel 8260999 → 33142818 (4.01x, limit 5.00x) |
| scale | list-literal build | 4.12x | ≤ 5x | PASS | stage_copied_bytes 200881 → 827269 (4.12x, limit 5.00x) |
| scale | method-chain check | 4.18x | ≤ 5x | PASS | stage_copied_bytes 23374 → 97691 (4.18x, limit 5.00x) |
| scale | method-chain fmt | 3.97x | ≤ 5x | PASS | stage_fuel 12237986 → 48621294 (3.97x, limit 5.00x) |
| scale | method-chain build | 4.00x | ≤ 5x | PASS | lexed_bytes 8000 → 32000 (4.00x, limit 5.00x) |
| scale | pipe-chain check | 4.25x | ≤ 5x | PASS | stage_copied_bytes 13169 → 55983 (4.25x, limit 5.00x) |
| scale | pipe-chain fmt | 3.98x | ≤ 5x | PASS | stage_fuel 7148746 → 28454087 (3.98x, limit 5.00x) |
| scale | pipe-chain build | 4.00x | ≤ 5x | PASS | stage_copied_bytes 114497 → 458266 (4.00x, limit 5.00x) |
| scale | question-chain check | 4.50x | ≤ 5x | PASS | stage_copied_bytes 75066 → 338079 (4.50x, limit 5.00x) |
| scale | question-chain fmt | 4.00x | ≤ 5x | PASS | stage_fuel 25997046 → 103903792 (4.00x, limit 5.00x) |
| scale | question-chain build | 4.41x | ≤ 5x | PASS | stage_copied_bytes 328069 → 1446027 (4.41x, limit 5.00x) |
| scale | if-nest check | 12.08x | ≤ 15.11x | PASS | lexed_bytes 1520 → 18368 (12.08x, limit 15.11x) |
| scale | if-nest fmt | 4.64x | ≤ 33.88x | PASS | stage_fuel 1512044 → 7008830 (4.64x, limit 33.88x) |
| scale | if-nest build | 12.08x | ≤ 15.11x | PASS | lexed_bytes 1520 → 18368 (12.08x, limit 15.11x) |
| scale | block-nest check | 12.23x | ≤ 15.29x | PASS | lexed_bytes 2240 → 27392 (12.23x, limit 15.29x) |
| scale | block-nest fmt | 4.60x | ≤ 28.32x | PASS | stage_fuel 1773849 → 8164189 (4.60x, limit 28.32x) |
| scale | block-nest build | 12.23x | ≤ 15.29x | PASS | lexed_bytes 2240 → 27392 (12.23x, limit 15.29x) |
| scale | for-nest check | 11.60x | ≤ 14.5x | PASS | lexed_bytes 1616 → 18752 (11.60x, limit 14.50x) |
| scale | for-nest fmt | 4.62x | ≤ 29.41x | PASS | stage_fuel 1615851 → 7469152 (4.62x, limit 29.41x) |
| scale | for-nest build | 11.60x | ≤ 14.5x | PASS | lexed_bytes 1616 → 18752 (11.60x, limit 14.50x) |
| scale | while-nest check | 12.08x | ≤ 15.11x | PASS | lexed_bytes 1520 → 18368 (12.08x, limit 15.11x) |
| scale | while-nest fmt | 4.68x | ≤ 33.88x | PASS | stage_fuel 1474820 → 6897732 (4.68x, limit 33.88x) |
| scale | while-nest build | 12.08x | ≤ 15.11x | PASS | lexed_bytes 1520 → 18368 (12.08x, limit 15.11x) |
| scale | match-nest check | 12.83x | ≤ 16.03x | PASS | lexed_bytes 4176 → 53568 (12.83x, limit 16.03x) |
| scale | match-nest fmt | 5.33x | ≤ 18.28x | PASS | stage_fuel 2086397 → 11118590 (5.33x, limit 18.28x) |
| scale | match-nest build | 12.83x | ≤ 16.03x | PASS | lexed_bytes 4176 → 53568 (12.83x, limit 16.03x) |
| scale | closure-nest check | 9.16x | ≤ 11.45x | PASS | lexed_bytes 930 → 8520 (9.16x, limit 11.45x) |
| scale | closure-nest fmt | 4.08x | ≤ 19.07x | PASS | stage_fuel 1209252 → 4938571 (4.08x, limit 19.07x) |
| scale | closure-nest build | 9.16x | ≤ 11.45x | PASS | lexed_bytes 930 → 8520 (9.16x, limit 11.45x) |
| scale | option-nest check | 4.72x | ≤ 5x | PASS | stage_fuel 1883680 → 8884233 (4.72x, limit 5.00x) |
| scale | option-nest fmt | 3.65x | ≤ 31.3x | PASS | stage_fuel 1041801 → 3803060 (3.65x, limit 31.30x) |
| scale | option-nest build | 4.26x | ≤ 5x | PASS | stage_copied_bytes 8433 → 35902 (4.26x, limit 5.00x) |
| scale | list-type-nest check | 4.56x | ≤ 5x | PASS | stage_fuel 3200105 → 14577498 (4.56x, limit 5.00x) |
| scale | list-type-nest fmt | 4.06x | ≤ 110.26x | PASS | stage_fuel 654443 → 2660230 (4.06x, limit 110.26x) |
| scale | list-type-nest build | 3.99x | ≤ 5x | PASS | stage_fuel 418931130 → 1673169862 (3.99x, limit 5.00x) |
| scale | generic-nest check | 20.68x | ≤ 5x | PASS | stage_fuel 305248 → 6312655 (20.68x, limit 5.00x) |
| scale | generic-nest fmt | 4.28x | ≤ 43.44x | PASS | stage_fuel 245870 → 1051672 (4.28x, limit 43.44x) |
| scale | generic-nest build | 4.25x | ≤ 5x | PASS | stage_fuel 16926213 → 71937009 (4.25x, limit 5.00x) |
| scale | paren-nest check | 4.01x | ≤ 5x | PASS | stage_copied_bytes 496 → 1989 (4.01x, limit 5.00x) |
| scale | paren-nest fmt | 3.84x | ≤ 154.02x | PASS | stage_fuel 514599 → 1975152 (3.84x, limit 154.02x) |
| scale | paren-nest build | 4.10x | ≤ 5x | PASS | stage_fuel 1558315 → 6388822 (4.10x, limit 5.00x) |
| scale | arith-nest check | 4.42x | ≤ 5x | PASS | stage_copied_bytes 1352 → 5976 (4.42x, limit 5.00x) |
| scale | arith-nest fmt | 3.59x | ≤ 18.79x | PASS | stage_fuel 1094523 → 3927837 (3.59x, limit 18.79x) |
| scale | arith-nest build | 4.44x | ≤ 5x | PASS | stage_copied_bytes 6121 → 27162 (4.44x, limit 5.00x) |
| scale | bool-nest check | 4.38x | ≤ 5x | PASS | stage_copied_bytes 1024 → 4490 (4.38x, limit 5.00x) |
| scale | bool-nest fmt | 3.54x | ≤ 21.12x | PASS | stage_fuel 848680 → 3002394 (3.54x, limit 21.12x) |
| scale | bool-nest build | 4.49x | ≤ 5x | PASS | stage_copied_bytes 3871 → 17387 (4.49x, limit 5.00x) |
| scale | bit-nest check | 4.45x | ≤ 5x | PASS | stage_copied_bytes 2699 → 12019 (4.45x, limit 5.00x) |
| scale | bit-nest fmt | 3.74x | ≤ 19.67x | PASS | stage_fuel 2177452 → 8147637 (3.74x, limit 19.67x) |
| scale | bit-nest build | 4.57x | ≤ 5x | PASS | stage_copied_bytes 9906 → 45248 (4.57x, limit 5.00x) |
| scale | tuple-nest check | 4.22x | ≤ 5x | PASS | stage_copied_bytes 1995 → 8426 (4.22x, limit 5.00x) |
| scale | tuple-nest fmt | 3.83x | ≤ 53.69x | PASS | stage_fuel 1317492 → 5045860 (3.83x, limit 53.69x) |
| scale | tuple-nest build | 4.13x | ≤ 5x | PASS | stage_copied_bytes 9680 → 39976 (4.13x, limit 5.00x) |
| scale | tuple-nest-string check | 4.22x | ≤ 5x | PASS | stage_copied_bytes 2032 → 8583 (4.22x, limit 5.00x) |
| scale | tuple-nest-string fmt | 3.81x | ≤ 38.4x | PASS | stage_fuel 1325984 → 5053211 (3.81x, limit 38.40x) |
| scale | tuple-nest-string build | 4.07x | ≤ 5x | PASS | stage_fuel 27870904 → 113403822 (4.07x, limit 5.00x) |
| scale | if-expr-nest check | - | ≤ 5x | PASS | stage_fuel 0 → 5133534 (∞x, limit 5.00x) |
| scale | if-expr-nest fmt | 3.68x | ≤ 25.53x | PASS | stage_fuel 781314 → 2875274 (3.68x, limit 25.53x) |
| scale | if-expr-nest build | 4.09x | ≤ 5x | PASS | stage_copied_bytes 2803 → 11457 (4.09x, limit 5.00x) |
| scale | call-nest check | - | ≤ 5x | PASS | stage_fuel 0 → 1324047 (∞x, limit 5.00x) |
| scale | call-nest fmt | 4.32x | ≤ 171.88x | PASS | stage_fuel 404025 → 1745591 (4.32x, limit 171.88x) |
| scale | call-nest build | 2.74x | ≤ 5x | PASS | stage_fuel 5647565 → 15474588 (2.74x, limit 5.00x) |
| scale | index-nest check | 4.86x | ≤ 5x | PASS | stage_fuel 1904933 → 9250580 (4.86x, limit 5.00x) |
| scale | index-nest fmt | 4.70x | ≤ 187x | PASS | stage_fuel 319172 → 1500058 (4.70x, limit 187.00x) |
| scale | index-nest build | 9.16x | ≤ 5x | PASS | stage_fuel 4891328 → 44785225 (9.16x, limit 5.00x) |
| scale | fn-nest check | 10.74x | ≤ 13.42x | PASS | lexed_bytes 1824 → 19584 (10.74x, limit 13.42x) |
| scale | fn-nest fmt | 4.62x | ≤ 23.87x | PASS | stage_fuel 1609863 → 7441644 (4.62x, limit 23.87x) |
| scale | fn-nest build | 10.74x | ≤ 13.42x | PASS | lexed_bytes 1824 → 19584 (10.74x, limit 13.42x) |
| scale | module-path-nest check | 11.49x | ≤ 14.36x | PASS | lexed_bytes 1231 → 14143 (11.49x, limit 14.36x) |
| scale | module-path-nest fmt | 7.92x | ≤ 14.42x | PASS | stage_fuel 4049256 → 32083733 (7.92x, limit 14.42x) |
| scale | module-path-nest build | 11.49x | ≤ 14.36x | PASS | lexed_bytes 1231 → 14143 (11.49x, limit 14.36x) |
| scale | nested-functions-with-a-row check | 11.66x | ≤ 14.57x | PASS | lexed_bytes 387 → 4512 (11.66x, limit 14.57x) |
| scale | nested-generic-functions check | 11.09x | ≤ 13.86x | PASS | lexed_bytes 540 → 5989 (11.09x, limit 13.86x) |
| scale | wide-functions-with-a-row check | 4.30x | ≤ 5.2x | PASS | stage_fuel 68876540 → 296139494 (4.30x, limit 5.20x) |
| scale | ring-of-function-values check | 4.20x | ≤ 5.18x | PASS | stage_fuel 84684947 → 355377457 (4.20x, limit 5.18x) |
| scale | omitted-results check | 4.12x | ≤ 5.15x | PASS | lexed_bytes 6488 → 26740 (4.12x, limit 5.15x) |
| scale | omitted-results-from-main check | 4.12x | ≤ 5.15x | PASS | lexed_bytes 6488 → 26740 (4.12x, limit 5.15x) |
| scale | omitted-results-reading-a-binding check | 4.12x | ≤ 5.15x | PASS | lexed_bytes 6488 → 26740 (4.12x, limit 5.15x) |
| scale | omitted-results-in-a-cycle check | 4.20x | ≤ 5.15x | PASS | stage_fuel 102140693 → 429203781 (4.20x, limit 5.15x) |
| scale | omitted-results-reading-a-later-binding check | 4.12x | ≤ 5.15x | PASS | lexed_bytes 6488 → 26740 (4.12x, limit 5.15x) |
| scale | omitted-results-naming-a-later-binding check | 4.12x | ≤ 5.15x | PASS | lexed_bytes 6488 → 26740 (4.12x, limit 5.15x) |
| scale | inferred-results-and-rows check | 4.51x | ≤ 5.43x | PASS | stage_fuel 45476107 → 204874304 (4.51x, limit 5.43x) |
| scale | rows-in-a-ring check | 4.07x | ≤ 5.08x | PASS | stage_fuel 150976985 → 615164071 (4.07x, limit 5.08x) |
| scale | rows-through-a-hub check | 4.08x | ≤ 5.07x | PASS | stage_copied_bytes 269215 → 1099196 (4.08x, limit 5.07x) |
| scale | rows-in-a-call-cycle check | 4.30x | ≤ 5.19x | PASS | stage_fuel 62813376 → 269805760 (4.30x, limit 5.19x) |
| scale | rows-in-a-wide-call-cycle check | 4.26x | ≤ 5.32x | PASS | lexed_bytes 34720 → 147820 (4.26x, limit 5.32x) |
| scale | rows-callee-first check | 4.19x | ≤ 5.19x | PASS | stage_fuel 64276440 → 269018799 (4.19x, limit 5.19x) |
| scale | rows-callee-first-wide check | 4.21x | ≤ 5.26x | PASS | lexed_bytes 35224 → 148324 (4.21x, limit 5.26x) |
| scale | same-named-methods check | 4.04x | ≤ 5.05x | PASS | lexed_bytes 33268 → 134518 (4.04x, limit 5.05x) |
| scale | generic-aliases check | 5.00x | ≤ 5.54x | PASS | stage_fuel 11620722 → 58053612 (5.00x, limit 5.54x) |
| scale | generic-aliases-unmet check | 4.88x | ≤ 5.54x | PASS | stage_fuel 14042673 → 68571257 (4.88x, limit 5.54x) |
| scale | generic-aliases-of-a-type check | 5.42x | ≤ 5.54x | PASS | stage_fuel 11898176 → 64482552 (5.42x, limit 5.54x) |
| scale | aliases-past-the-depth check | 4.31x | ≤ 5.32x | PASS | stage_copied_bytes 4341556 → 18703565 (4.31x, limit 5.32x) |
| scale | public-aliases-past-the-depth check | 4.85x | ≤ 5.15x | PASS | stage_copied_bytes 1409645 → 6833645 (4.85x, limit 5.15x) |
| scale | chain-of-structs check | 4.20x | ≤ 5.25x | PASS | lexed_bytes 14228 → 59727 (4.20x, limit 5.25x) |
| scale | chain-of-generic-structs check | 4.09x | ≤ 5.11x | PASS | lexed_bytes 19166 → 78416 (4.09x, limit 5.11x) |
| scale | users-of-a-growing-struct check | 4.89x | ≤ 5.35x | PASS | stage_fuel 9611377 → 46979549 (4.89x, limit 5.35x) |
| scale | calls-on-a-growing-struct check | 4.11x | ≤ 5.12x | PASS | stage_fuel 71395161 → 293286421 (4.11x, limit 5.12x) |
| scale | ring-of-growing-structs check | 4.24x | ≤ 5.3x | PASS | lexed_bytes 5562 → 23562 (4.24x, limit 5.30x) |
| scale | ring-of-structs check | 4.27x | ≤ 5.18x | PASS | stage_fuel 42766950 → 182438249 (4.27x, limit 5.18x) |
| scale | chain-of-moved-structs check | 4.33x | ≤ 5.38x | PASS | stage_fuel 69399239 → 300283023 (4.33x, limit 5.38x) |
| scale | chain-of-moved-newtypes check | 4.34x | ≤ 5.43x | PASS | lexed_bytes 5776 → 25076 (4.34x, limit 5.43x) |
| scale | chain-into-a-ring-of-structs check | 4.16x | ≤ 5.18x | PASS | stage_fuel 41212691 → 171270531 (4.16x, limit 5.18x) |
| scale | comb-of-struct-rings check | 4.15x | ≤ 5.19x | PASS | lexed_bytes 18266 → 75866 (4.15x, limit 5.19x) |
| scale | doubled-references check | 5.22x | ≤ 5.63x | PASS | stage_copied_bytes 3272 → 17076 (5.22x, limit 5.63x) |
| scale | chain-of-list-types check | 6.74x | ≤ 5.62x | PASS | stage_fuel 3283342 → 22135643 (6.74x, limit 5.62x) |
| scale | doubled-open-literals check | 5.15x | ≤ 5.66x | PASS | stage_fuel 1654399 → 8523555 (5.15x, limit 5.66x) |
| scale | doubled-tuple-in-a-generic-call check | 4.57x | ≤ 5.66x | PASS | stage_copied_bytes 2149 → 9823 (4.57x, limit 5.66x) |
| scale | doubled-tuple-through-aliases check | 5.44x | ≤ 5.66x | PASS | stage_fuel 4266904 → 23191605 (5.44x, limit 5.66x) |
| scale | doubled-projection check | 4.33x | ≤ 5.42x | PASS | lexed_bytes 540 → 2340 (4.33x, limit 5.42x) |
| scale | doubled-parameter check | 4.33x | ≤ 5.42x | PASS | lexed_bytes 540 → 2340 (4.33x, limit 5.42x) |
| scale | doubled-struct-at-wire check | 4.58x | ≤ 5.57x | PASS | stage_copied_bytes 2299 → 10521 (4.58x, limit 5.57x) |
| scale | doubled-struct-at-a-marker check | 4.58x | ≤ 5.57x | PASS | stage_copied_bytes 2299 → 10521 (4.58x, limit 5.57x) |
| scale | nest-of-generic-calls check | 5.27x | ≤ 6.5x | PASS | stage_copied_bytes 290 → 1528 (5.27x, limit 6.50x) |
| scale | nest-of-a-parameter check | - | ≤ 6.5x | PASS | stage_fuel 0 → 5162240 (∞x, limit 6.50x) |
| scale | nest-of-nine-parameters check | 7.81x | ≤ 6.5x | PASS | stage_fuel 2442208 → 19077006 (7.81x, limit 6.50x) |
| scale | aliases-that-do-not-copy check | 7.31x | ≤ 5.59x | PASS | known superlinear, #3384: stage_copied_bytes 23796 → 173885 (7.31x, limit 5.59x) |
| scale | variants-with-shared-data check | 4.26x | ≤ 5.32x | PASS | lexed_bytes 10744 → 45744 (4.26x, limit 5.32x) |
| scale | self-recursive-bounds check | 4.35x | ≤ 5.43x | PASS | lexed_bytes 568 → 2468 (4.35x, limit 5.43x) |
| scale | wide-local-headers check | 4.38x | ≤ 5.48x | PASS | lexed_bytes 1464 → 6414 (4.38x, limit 5.48x) |
| scale | nested-local-headers check | 9.92x | ≤ 12.4x | PASS | lexed_bytes 288 → 2858 (9.92x, limit 12.40x) |
| scale | wide-header-outlives check | 4.39x | ≤ 5.21x | PASS | stage_fuel 27640266 → 121340198 (4.39x, limit 5.21x) |
| scale | deep-header-outlives check | - | ≤ 7.5x | PASS | stage_fuel 0 → 7724368 (∞x, limit 7.50x) |
| scale | marker-of-growing-enums check | 4.37x | ≤ 5.38x | PASS | stage_fuel 714937816 → 3126864412 (4.37x, limit 5.38x) |
| scale | marker-that-enums-lack check | 4.38x | ≤ 5.38x | PASS | stage_fuel 719253410 → 3146742180 (4.38x, limit 5.38x) |
| scale | derived-types check | 4.17x | ≤ 5.21x | PASS | lexed_bytes 23848 → 99448 (4.17x, limit 5.21x) |
| scale | local-types check | 4.06x | ≤ 5.08x | PASS | lexed_bytes 30570 → 124170 (4.06x, limit 5.08x) |
| scale | nested-ifs check | 12.72x | ≤ 15.89x | PASS | lexed_bytes 1816 → 23092 (12.72x, limit 15.89x) |
| scale | nested-matches check | - | ≤ 17.49x | PASS | stage_fuel 0 → 8279715 (∞x, limit 17.49x) |
| scale | nested-closures check | 11.47x | ≤ 14.33x | PASS | lexed_bytes 688 → 7888 (11.47x, limit 14.33x) |
| scale | nested-functions check | 10.64x | ≤ 13.3x | PASS | lexed_bytes 784 → 8344 (10.64x, limit 13.30x) |
| scale | nested-loops check | 12.50x | ≤ 15.63x | PASS | lexed_bytes 1864 → 23302 (12.50x, limit 15.63x) |
| scale | nested-parentheses check | 4.82x | ≤ 5.22x | PASS | stage_fuel 1121650 → 5401868 (4.82x, limit 5.22x) |
| scale | long-sum check | 4.15x | ≤ 5.01x | PASS | stage_copied_bytes 33207 → 137720 (4.15x, limit 5.01x) |
| scale | long-list check | 4.18x | ≤ 5.01x | PASS | stage_copied_bytes 80415 → 335950 (4.18x, limit 5.01x) |
| scale | many-statements check | 4.30x | ≤ 5.06x | PASS | stage_copied_bytes 89034 → 382591 (4.30x, limit 5.06x) |
| scale | generic-calls check | 4.13x | ≤ 5.03x | PASS | stage_copied_bytes 19486 → 80537 (4.13x, limit 5.03x) |
| scale | deferred-questions check | 4.38x | ≤ 5.03x | PASS | stage_copied_bytes 50012 → 219143 (4.38x, limit 5.03x) |
| scale | literals-solved-later check | 4.22x | ≤ 5.16x | PASS | stage_copied_bytes 47829 → 201768 (4.22x, limit 5.16x) |
| scale | many-mutable-locals check | 4.23x | ≤ 5.17x | PASS | stage_copied_bytes 138961 → 587288 (4.23x, limit 5.17x) |
| scale | using-bindings check | 4.07x | ≤ 5.09x | PASS | lexed_bytes 37486 → 152686 (4.07x, limit 5.09x) |
| scale | function-values-used-widely check | 4.22x | ≤ 5.08x | PASS | stage_copied_bytes 9413 → 39713 (4.22x, limit 5.08x) |
| scale | function-values-used-deeply check | - | ≤ 24.23x | PASS | stage_fuel 0 → 272307 (∞x, limit 24.23x) |
| scale | chain-of-function-values check | 4.22x | ≤ 5.15x | PASS | stage_copied_bytes 41941 → 176809 (4.22x, limit 5.15x) |
| scale | closure-choices-of-4 check | 12.83x | ≤ 16.04x | PASS | lexed_bytes 240 → 3080 (12.83x, limit 16.04x) |
| scale | closure-choices-of-12 check | 12.83x | ≤ 16.04x | PASS | lexed_bytes 240 → 3080 (12.83x, limit 16.04x) |
| scale | pushes-to-top-level-lists check | 4.19x | ≤ 5.15x | PASS | stage_copied_bytes 148238 → 621835 (4.19x, limit 5.15x) |
| scale | chain-of-constants check | 4.33x | ≤ 5.41x | PASS | lexed_bytes 8254 → 35754 (4.33x, limit 5.41x) |
| scale | top-level-constants check | 4.24x | ≤ 5.3x | PASS | lexed_bytes 38155 → 161655 (4.24x, limit 5.30x) |
| scale | wide-const-inference check | 5.11x | ≤ 6.4x | PASS | stage_copied_bytes 396 → 2024 (5.11x, limit 6.40x) |
| scale | deep-const-inference check | 10.48x | ≤ 8.15x | PASS | stage_fuel 1097041 → 11494265 (10.48x, limit 8.15x) |
| scale | const-inference-of-a-local-function check | 4.14x | ≤ 5.03x | PASS | stage_copied_bytes 17114 → 70837 (4.14x, limit 5.03x) |
| scale | const-inference-across-bodies check | 4.04x | ≤ 5.06x | PASS | lexed_bytes 15766 → 63766 (4.04x, limit 5.06x) |
| scale | prefix-operators check | 4.72x | ≤ 5.01x | PASS | stage_fuel 6457618 → 30502961 (4.72x, limit 5.01x) |
| scale | joined-list check | 4.47x | ≤ 5.59x | PASS | lexed_bytes 2882 → 12882 (4.47x, limit 5.59x) |
| scale | newtype-constructors check | 4.12x | ≤ 5.12x | PASS | stage_fuel 76029234 → 312890477 (4.12x, limit 5.12x) |
| scale | nested-newtype-constructors check | 6.21x | ≤ 7.5x | PASS | stage_copied_bytes 33647 → 208808 (6.21x, limit 7.50x) |
| scale | function-arguments-across-bodies check | 4.16x | ≤ 5.15x | PASS | stage_fuel 132174559 → 549775144 (4.16x, limit 5.15x) |
| scale | function-arguments-nested check | 6.35x | ≤ 7.5x | PASS | stage_copied_bytes 381 → 2421 (6.35x, limit 7.50x) |
| scale | calls-that-know-their-caller check | 4.26x | ≤ 5.01x | PASS | stage_copied_bytes 166668 → 709289 (4.26x, limit 5.01x) |
| scale | small-functions check | 4.09x | ≤ 5.03x | PASS | stage_fuel 122509458 → 501625789 (4.09x, limit 5.03x) |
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
| scale | nest-of-tuples check | 10.41x | ≤ 5.72x | PASS | stage_fuel 911529 → 9490115 (10.41x, limit 5.72x) |
| scale | nest-of-options check | 4.87x | ≤ 5.58x | PASS | stage_copied_bytes 1381 → 6730 (4.87x, limit 5.58x) |
| scale | nest-of-referenced-patterns check | 7.09x | ≤ 5.85x | PASS | stage_fuel 2486616 → 17632503 (7.09x, limit 5.85x) |
| scale | match-of-two-arms-per-column check | 4.13x | ≤ 50.88x | PASS | stage_fuel 2178674 → 8995810 (4.13x, limit 50.88x) |
| scale | local-traits-of-one-method check | 4.12x | ≤ 5.15x | PASS | lexed_bytes 17420 → 71720 (4.12x, limit 5.15x) |
| scale | bounded-traits-of-one-method check | 4.20x | ≤ 5.24x | PASS | lexed_bytes 36336 → 152436 (4.20x, limit 5.24x) |
| scale | inherent-members-of-one-name check | 4.05x | ≤ 5.05x | PASS | stage_copied_bytes 552916 → 2237967 (4.05x, limit 5.05x) |
| scale | same-name-traits check | 4.20x | ≤ 5.25x | PASS | lexed_bytes 21292 → 89392 (4.20x, limit 5.25x) |
| scale | calls-of-one-trait check | 4.18x | ≤ 5.23x | PASS | lexed_bytes 10748 → 44948 (4.18x, limit 5.23x) |
| scale | calls-beside-a-blanket check | 4.18x | ≤ 5.23x | PASS | lexed_bytes 10748 → 44948 (4.18x, limit 5.23x) |
| scale | struct-of-many-traits check | 4.23x | ≤ 5.28x | PASS | lexed_bytes 11712 → 49512 (4.23x, limit 5.28x) |
| scale | bound-dispatch check | 4.06x | ≤ 5.08x | PASS | lexed_bytes 18994 → 77194 (4.06x, limit 5.08x) |
| scale | trait-value-dispatch check | 4.07x | ≤ 5.09x | PASS | lexed_bytes 23244 → 94644 (4.07x, limit 5.09x) |
| scale | nested-method-choice check | 5.02x | ≤ 5.94x | PASS | stage_copied_bytes 887 → 4451 (5.02x, limit 5.94x) |
| scale | instance-per-argument check | 4.63x | ≤ 5.22x | PASS | stage_fuel 184655060 → 855127385 (4.63x, limit 5.22x) |
| scale | method-calls-through-bounds check | 4.61x | ≤ 5.34x | PASS | stage_fuel 54022787 → 249082068 (4.61x, limit 5.34x) |
| scale | associated-calls-through-bounds check | 4.65x | ≤ 5.36x | PASS | stage_fuel 43899810 → 204181559 (4.65x, limit 5.36x) |
| scale | row-of-traits-reversed check | 4.24x | ≤ 5.3x | PASS | lexed_bytes 7220 → 30620 (4.24x, limit 5.30x) |
| scale | failing-calls-of-shared-traits check | 4.20x | ≤ 5.24x | PASS | lexed_bytes 5352 → 22452 (4.20x, limit 5.24x) |
| scale | failing-calls-of-own-traits check | 4.22x | ≤ 5.27x | PASS | lexed_bytes 4008 → 16908 (4.22x, limit 5.27x) |
| scale | opaque-results check | 4.54x | ≤ 5.68x | PASS | lexed_bytes 244 → 1108 (4.54x, limit 5.68x) |
| scale | supplied-requirements check | 4.25x | ≤ 5.08x | PASS | stage_copied_bytes 19574 → 83231 (4.25x, limit 5.08x) |
| scale | supplied-requirements-under-providers check | 6.17x | ≤ 7.71x | PASS | lexed_bytes 3156 → 19476 (6.17x, limit 7.71x) |
| scale | supplied-requirements-across-bodies check | 4.87x | ≤ 5.23x | PASS | stage_fuel 134937099 → 657227204 (4.87x, limit 5.23x) |
| scale | competing-scopes check | 4.27x | ≤ 5.15x | PASS | stage_copied_bytes 62006 → 264955 (4.27x, limit 5.15x) |
| scale | constrained-competing-scopes check | 4.41x | ≤ 5.15x | PASS | stage_copied_bytes 121909 → 537084 (4.41x, limit 5.15x) |
| scale | wide-outlives check | 4.62x | ≤ 5.2x | PASS | stage_fuel 92386038 → 426742854 (4.62x, limit 5.20x) |
| scale | deep-outlives check | 10.38x | ≤ 8.21x | PASS | stage_fuel 1697886 → 17628388 (10.38x, limit 8.21x) |
| scale | wide-outlives-with-constants check | 4.61x | ≤ 5.18x | PASS | stage_fuel 104375022 → 480650868 (4.61x, limit 5.18x) |
| scale | deep-outlives-with-constants check | 6.44x | ≤ 8.04x | PASS | lexed_bytes 303 → 1950 (6.44x, limit 8.04x) |
| scale | wide-outlives-by-head check | 5.08x | ≤ 5.21x | PASS | stage_fuel 96936847 → 492657406 (5.08x, limit 5.21x) |
| scale | deep-outlives-by-head check | 8.68x | ≤ 8.21x | PASS | stage_fuel 2175384 → 18880078 (8.68x, limit 8.21x) |
| scale | wide-outlives-by-argument check | 5.06x | ≤ 5.19x | PASS | stage_fuel 94323023 → 477168892 (5.06x, limit 5.19x) |
| scale | deep-outlives-by-argument check | 6.00x | ≤ 7.5x | PASS | stage_copied_bytes 489 → 2934 (6.00x, limit 7.50x) |
| scale | conversions-with-outlives check | 4.37x | ≤ 5.2x | PASS | stage_fuel 18522452 → 80923371 (4.37x, limit 5.20x) |
| scale | conversions-with-deep-outlives check | 9.70x | ≤ 7.68x | PASS | stage_fuel 1443357 → 13998088 (9.70x, limit 7.68x) |
| scale | copies-that-close check | 4.21x | ≤ 5.26x | PASS | lexed_bytes 2246 → 9446 (4.21x, limit 5.26x) |
| scale | copies-that-do-not-close check | 4.42x | ≤ 5.26x | PASS | stage_fuel 6647428 → 29354870 (4.42x, limit 5.26x) |
| scale | element-loans check | 4.21x | ≤ 5.26x | PASS | lexed_bytes 4394 → 18494 (4.21x, limit 5.26x) |
| scale | element-pushes check | 4.20x | ≤ 5.08x | PASS | stage_copied_bytes 21322 → 89593 (4.20x, limit 5.08x) |
| scale | reference-calls check | 4.63x | ≤ 5.08x | PASS | stage_fuel 11791493 → 54638262 (4.63x, limit 5.08x) |
| scale | loans-of-one-local check | 4.38x | ≤ 5.11x | PASS | stage_fuel 58126900 → 254433904 (4.38x, limit 5.11x) |
| scale | exclusive-loan-beside-patterns check | 4.95x | ≤ 5.85x | PASS | stage_copied_bytes 3075 → 15226 (4.95x, limit 5.85x) |
| scale | exclusive-loan-in-loops check | 6.11x | ≤ 7.58x | PASS | stage_copied_bytes 1321 → 8073 (6.11x, limit 7.58x) |
| scale | views-of-many-enums check | 4.07x | ≤ 5.09x | PASS | lexed_bytes 15628 → 63628 (4.07x, limit 5.09x) |
| scale | crossing-closures check | 4.17x | ≤ 5.21x | PASS | stage_copied_bytes 164122 → 684429 (4.17x, limit 5.21x) |
| scale | many-traits-from-modules check | 4.25x | ≤ 5.31x | PASS | lexed_bytes 8904 → 37854 (4.25x, limit 5.31x) |
| scale | modules-of-one-type check | 4.17x | ≤ 5.21x | PASS | lexed_bytes 2920 → 12170 (4.17x, limit 5.21x) |
| scale | chain-of-modules check | 4.16x | ≤ 5.2x | PASS | lexed_bytes 3399 → 14148 (4.16x, limit 5.20x) |
| scale | chain-of-modules-with-a-trait check | 4.15x | ≤ 5.18x | PASS | lexed_bytes 6231 → 25830 (4.15x, limit 5.18x) |
| scale | chain-of-modules-with-one-trait check | 4.14x | ≤ 5.17x | PASS | stage_copied_bytes 295276 → 1222022 (4.14x, limit 5.17x) |
| scale | chain-of-modules-with-own-traits check | 4.90x | ≤ 5.22x | PASS | stage_fuel 344626874 → 1690002337 (4.90x, limit 5.22x) |
| scale | linted-derives-of-a-ring-of-modules lint | 4.19x | ≤ 5.24x | PASS | lexed_bytes 11712 → 49062 (4.19x, limit 5.24x) |
| scale | linted-bodies lint | 4.15x | ≤ 5.18x | PASS | stage_fuel 80734876 → 334965097 (4.15x, limit 5.18x) |
| scale | nested-functions build | 11.66x | ≤ 14.57x | PASS | lexed_bytes 387 → 4512 (11.66x, limit 14.57x) |
| scale | wide-functions build | 4.35x | ≤ 5.26x | PASS | module_bytes 14825 → 64442 (4.35x, limit 5.26x) |
| scale | ring-of-function-values build | 4.23x | ≤ 5.24x | PASS | module_bytes 10866 → 45929 (4.23x, limit 5.24x) |
| scale | chain-of-omitted-results build | 4.33x | ≤ 5.42x | PASS | lexed_bytes 1186 → 5138 (4.33x, limit 5.42x) |
| scale | moves-and-borrows build | 4.27x | ≤ 5.34x | PASS | lexed_bytes 6142 → 26242 (4.27x, limit 5.34x) |
| scale | captures build | 4.28x | ≤ 5.14x | PASS | stage_fuel 213687883 → 914806849 (4.28x, limit 5.14x) |
| scale | captures-of-siblings build | 4.19x | ≤ 5.23x | PASS | stage_copied_bytes 187107 → 783430 (4.19x, limit 5.23x) |
| scale | inputs-of-a-function-value build | 6.37x | ≤ 6.89x | PASS | stage_fuel 3523802 → 22437450 (6.37x, limit 6.89x) |
| scale | copied-inputs-of-a-function-value build | 6.08x | ≤ 6.91x | PASS | stage_fuel 12551799 → 76362874 (6.08x, limit 6.91x) |
| scale | copies-of-inputs build | 7.38x | ≤ 7.87x | PASS | stage_fuel 8118012 → 59875861 (7.38x, limit 7.87x) |
| scale | waits-with-results build | 4.71x | ≤ 5.52x | PASS | stage_fuel 454459454 → 2139820343 (4.71x, limit 5.52x) |
| scale | waits-in-a-row build | 4.55x | ≤ 5.03x | PASS | stage_fuel 459841234 → 2093030539 (4.55x, limit 5.03x) |
| scale | waits-that-stay-live build | 4.49x | ≤ 5.4x | PASS | stage_fuel 222835293 → 1000177602 (4.49x, limit 5.40x) |
| scale | waits-under-two-loops build | 4.95x | ≤ 5.12x | PASS | stage_fuel 729372457 → 3609875755 (4.95x, limit 5.12x) |
| scale | waits-under-twenty-loops build | 4.86x | ≤ 5.05x | PASS | stage_fuel 769679429 → 3737294357 (4.86x, limit 5.05x) |
| scale | loops-around-waits build | 1.06x | ≤ 1.25x | PASS | stage_fuel 4773850244 → 5051782595 (1.06x, limit 1.25x) |
| scale | loops-around-values build | 1.10x | ≤ 1.25x | PASS | stage_fuel 2178829810 → 2401053499 (1.10x, limit 1.25x) |
| scale | else-if-past-live-values build | 4.42x | ≤ 5.26x | PASS | stage_copied_bytes 609941 → 2698210 (4.42x, limit 5.26x) |
| scale | live-strings build | 4.42x | ≤ 5.13x | PASS | stage_copied_bytes 2803346 → 12389898 (4.42x, limit 5.13x) |
| scale | partial-drops build | 4.35x | ≤ 5.02x | PASS | stage_copied_bytes 335871 → 1460957 (4.35x, limit 5.02x) |
| scale | if-values build | 4.24x | ≤ 5.03x | PASS | stage_copied_bytes 175161 → 741929 (4.24x, limit 5.03x) |
| scale | ifs-of-and build | 4.37x | ≤ 5.03x | PASS | stage_copied_bytes 221679 → 968311 (4.37x, limit 5.03x) |
| scale | ifs-of-or build | 4.37x | ≤ 5.03x | PASS | stage_copied_bytes 222175 → 970307 (4.37x, limit 5.03x) |
| scale | ifs-of-not build | 4.42x | ≤ 5.03x | PASS | stage_copied_bytes 235344 → 1041097 (4.42x, limit 5.03x) |
| scale | whiles-of-and build | 4.52x | ≤ 5.03x | PASS | stage_copied_bytes 267594 → 1209691 (4.52x, limit 5.03x) |
| scale | if-elses-of-or build | 4.46x | ≤ 5.03x | PASS | stage_copied_bytes 316166 → 1410996 (4.46x, limit 5.03x) |
| scale | continues-of-and build | 4.57x | ≤ 5.03x | PASS | stage_copied_bytes 371267 → 1696007 (4.57x, limit 5.03x) |
| scale | dispatch-on-literals build | 4.43x | ≤ 5.09x | PASS | stage_copied_bytes 14700323 → 65148676 (4.43x, limit 5.09x) |
| scale | dispatch-on-strings build | 4.41x | ≤ 5.08x | PASS | module_bytes 76958 → 339462 (4.41x, limit 5.08x) |
| scale | matches-through-a-reference build | 4.58x | ≤ 5.07x | PASS | stage_copied_bytes 510585 → 2339206 (4.58x, limit 5.07x) |
| scale | closures-in-a-closure build | 4.55x | ≤ 5.08x | PASS | stage_copied_bytes 796045 → 3618843 (4.55x, limit 5.08x) |
| scale | closures-twenty-deep build | 4.52x | ≤ 5.04x | PASS | stage_copied_bytes 836750 → 3779961 (4.52x, limit 5.04x) |
| scale | joins-of-comparisons build | 4.44x | ≤ 5.05x | PASS | stage_copied_bytes 643198 → 2857673 (4.44x, limit 5.05x) |
| scale | deep-joins-of-comparisons build | 4.85x | ≤ 5.03x | PASS | stage_copied_bytes 5137162 → 24903936 (4.85x, limit 5.03x) |
| scale | depth-of-joins build | 6.90x | ≤ 7.64x | PASS | stage_copied_bytes 3059704 → 21117391 (6.90x, limit 7.64x) |
| scale | closures-with-strings build | 4.28x | ≤ 5.28x | PASS | stage_copied_bytes 450691 → 1930861 (4.28x, limit 5.28x) |
| scale | chain-of-structs build | 4.32x | ≤ 5.4x | PASS | lexed_bytes 6447 → 27846 (4.32x, limit 5.40x) |
| scale | chain-of-counted-structs build | 4.36x | ≤ 5.36x | PASS | module_bytes 12477 → 54446 (4.36x, limit 5.36x) |
| scale | chain-of-counted-structs build --release | 5.30x | ≤ 5.36x | PASS | stage_copied_bytes 1062755 → 5628301 (5.30x, limit 5.36x) |
| scale | chain-of-structs-by-value build | 4.35x | ≤ 5.36x | PASS | module_bytes 4104 → 17840 (4.35x, limit 5.36x) |
| scale | moved-fields build | 4.87x | ≤ 5.35x | PASS | stage_fuel 220061938 → 1071403622 (4.87x, limit 5.35x) |
| scale | moved-fields-of-a-local build | 4.89x | ≤ 5.35x | PASS | stage_fuel 214579441 → 1048881517 (4.89x, limit 5.35x) |
| scale | doubled-value build | 7.65x | ≤ 9.24x | PASS | stage_copied_bytes 35658 → 272841 (7.65x, limit 9.24x) |
| scale | doubled-value-returned build | 7.65x | ≤ 9.2x | PASS | stage_copied_bytes 35814 → 273965 (7.65x, limit 9.20x) |
| scale | doubled-value build --release | 2.61x | ≤ 3.08x | PASS | stage_copied_bytes 143368 → 374378 (2.61x, limit 3.08x) |
| scale | list-of-a-doubled-byte build | 6.44x | ≤ 8.05x | PASS | lexed_bytes 174 → 1120 (6.44x, limit 8.05x) |
| scale | list-of-a-doubled-byte build --release | 6.94x | ≤ 8.05x | PASS | stage_fuel 17114937 → 118764680 (6.94x, limit 8.05x) |
| scale | structs-of-lists build --release | 4.08x | ≤ 5.09x | PASS | lexed_bytes 90218 → 367718 (4.08x, limit 5.09x) |
| scale | cloned-structs-of-lists build | 4.20x | ≤ 5.25x | PASS | lexed_bytes 5670 → 23820 (4.20x, limit 5.25x) |
| scale | powers build | 4.44x | ≤ 5x | PASS | stage_copied_bytes 504707 → 2242722 (4.44x, limit 5.00x) |
| scale | links-of-methods build | 4.03x | ≤ 5x | PASS | stage_copied_bytes 622908 → 2508933 (4.03x, limit 5.00x) |
| scale | minus-signs build | 4.37x | ≤ 5x | PASS | stage_copied_bytes 203670 → 889780 (4.37x, limit 5.00x) |
| scale | reads-of-references build | 4.30x | ≤ 5x | PASS | stage_copied_bytes 129860 → 558427 (4.30x, limit 5.00x) |
| scale | staircase-match build | 10.04x | ≤ 12.55x | PASS | lexed_bytes 118 → 1185 (10.04x, limit 12.55x) |
| scale | widening-sites check | 9.78x | ≤ 7.5x | PASS | stage_fuel 1247404 → 12194260 (9.78x, limit 7.50x) |
| scale | doubled-declarations check | 4.40x | ≤ 5.5x | PASS | lexed_bytes 1547 → 6808 (4.40x, limit 5.50x) |
| scale | aliases-top-first check | 4.49x | ≤ 5.27x | PASS | stage_copied_bytes 2565556 → 11515565 (4.49x, limit 5.27x) |
| scale | wrong-results check | 4.11x | ≤ 5.14x | PASS | lexed_bytes 123846 → 508846 (4.11x, limit 5.14x) |
| scale | unknown-names-in-a-local-function check | 4.06x | ≤ 5.07x | PASS | lexed_bytes 122692 → 497692 (4.06x, limit 5.07x) |
| scale | unknown-types-of-fields check | 4.09x | ≤ 5.11x | PASS | lexed_bytes 58296 → 238296 (4.09x, limit 5.11x) |
| scale | tested-modules test | 4.23x | ≤ 5.15x | PASS | stage_fuel 3316720234 → 14025870915 (4.23x, limit 5.15x) |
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
| fixit-safety | fix-its that add no error | 97.9% | ≥ 100.0% | FAIL | 47 of 48 alternatives safe, 47 clean; unsafe: const-declaration (+type-mismatch) |
| fmt | hd fmt, 10k lines | 24 ms | ≤ 200 ms | PASS |  |
| fmt | second hd fmt changes nothing | no change | idempotent | PASS |  |
| check-cost | checked run time / unchecked run time | 2.22x | ≤ 1.30x | FAIL | median of 7 interleaved paired ratios; checked 276 ms, unchecked 125 ms |
| dev-speed | geomean dev / optimized | 1.28x | ≤ 4.00x | PASS | fib 0.95x (dev minus optimized -0.30 ms/run), sum 1.33x (dev minus optimized 3.13 ms/run), string-build 1.81x (dev minus optimized 2.70 ms/run), map 1.21x (dev minus optimized 1.50 ms/run), sort 1.23x (dev minus optimized 0.90 ms/run) |
| dev-speed | worst case dev / optimized | 1.81x | ≤ 10.00x | PASS | string-build |
| proptest-perf | property cases per second | 115k/s | ≥ 100k/s | PASS | 6000 extra cases took 52 ms; hd test, median of 3 |
| proptest-perf | time to shrink a known failure | 4.0 ms | ≤ 1000 ms | PASS | seed 7, minimum price 1000, shrink=500 minus shrink=0, median of 3 |
| unit-test-perf | 1,000 unit tests, warm | 103 ms | ≤ 1000 ms | PASS |  |
| unit-test-perf | overhead per unit test | 94 µs | ≤ 1000 µs | PASS | 0 selected: 6.0 ms, 100 tests: 20 ms Timing change ≤10%: noise. |
| integration-test-perf | setup per integration test program | 1.0 ms | ≤ 20 ms | PASS | 0, 2, 10: 10.0, 13.0, 20.0 ms. Fitted startup 10.5 ms. |
| integration-test-perf | cost per doc test | 0.9 ms | ≤ 20 ms | PASS | 0, 2, 10: 10.0, 11.0, 19.0 ms. Fitted startup 9.6 ms. Timing change ≤10%: noise. |

## Pillar 2

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| resources | script | - | completes | FAIL | num-hd cold exited 101: error: fft/tests/axes.hd:45:16: ambiguous-type: a type argument has several instantiations through its bound; write it explicitly &#124; error: fft/tests/axes.hd:46:16: ambiguous-type: a type argument has several instantiations through its bound; write it explicitly |
| long-session | RSS growth, REPL inputs 100 to 1000 | - | weekly | N/A | scheduled weekly on Sunday at 00 UTC |
| startup | hd --version: wall time | 2.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: CPU time | 0.5 ms | ≤ 20 ms | PASS | CPU per launch including shell overhead, 20 sequential invocations |
| startup | hd --version: peak RSS | 4.4 MB | ≤ 10.0 MB | PASS | peak resident set including shared pages |
| startup | hd check empty.hd, just written: wall time | 5.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: CPU time | 4.0 ms | ≤ 20 ms | PASS | CPU per launch including shell overhead, 20 sequential invocations |
| startup | hd check empty.hd, just written: peak RSS | 46.0 MB | ≤ 10.0 MB | FAIL | peak resident set including shared pages |
| startup | hd check empty.hd, settled: wall time | 5.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: CPU time | 4.5 ms | ≤ 20 ms | PASS | CPU per launch including shell overhead, 20 sequential invocations |
| startup | hd check empty.hd, settled: peak RSS | 46.1 MB | ≤ 10.0 MB | FAIL | peak resident set including shared pages |
| concurrency | same edits, p95 latency at N = 4 vs N = 1 | 1.89x | ≤ 1.50x | FAIL | same edits, 4 logical CPUs, p95 72 ms vs solo 38 ms, 55/s, CPU/completion 43 ms |
| concurrency | same edits, p95 latency at N = 16 vs N = 1 | 5.39x | ≤ 6.00x | PASS | same edits, 4 logical CPUs, p95 205 ms vs solo 38 ms, 73/s, CPU/completion 40 ms |
| concurrency | distinct edits, p95 latency at N = 4 vs N = 1 | 2.08x | ≤ 1.50x | FAIL | distinct edits, 4 logical CPUs, p95 79 ms vs solo 38 ms, 50/s, CPU/completion 55 ms |
| concurrency | distinct edits, p95 latency at N = 16 vs N = 1 | 7.58x | ≤ 6.00x | FAIL | distinct edits, 4 logical CPUs, p95 288 ms vs solo 38 ms, 54/s, CPU/completion 59 ms |
| disk | artifacts per worktree | 10666 B | ≤ 10.0 MB | PASS | 10 files, shared 15511601 B. Four trees: private 42664 B, shared 16561120 B, shared growth 1049519 B |
| disk | toolchain, once per machine | 8.4 MB | recorded, no target | PASS | toolchain files: /home/runner/work/hd-lang/hd-lang/target/dist/hd |
| parallel-speedup | speedup, 50k lines, 4 threads on 2 cores vs 1 | 1.90x | ≥ 1.20x | PASS | by --jobs |
| cache-contention | dependency cache, 8 concurrent fetches: no corruption | intact | no corruption | PASS |  |
| cache-contention | dependency cache, 8 concurrent fetches: fetched once | 360 B | one fetch | PASS | one check 360 pack bytes, 2 connections. Parallel: 2 connections |
| cache-contention | compilation cache, 8 concurrent checks: no corruption | intact | no corruption | PASS |  |
| cache-contention | compilation cache, 8 concurrent checks: modules checked | 9 | one cold check, zero warm | PASS | one cold check: 9.0 modules. Eight warm checks: 0.0. |
| cache-growth | cache size after 100 edits, cap 5 MB | 4.4 MB | ≤ 5.0 MB | PASS | cap set by HD_CACHE_MAX_SIZE |
| io-per-check | source files read, warm check after one edit | 1 | ≤ 1 | PASS | 1 stat'ed; 79 source files; edited src/m039.hd |
| fetch-dedup | connections to the remote, 4 worktrees | 2 | = the first worktree's | PASS | first tree 2 connections, 360 pack bytes. Four trees 360 pack bytes. |

## Pillar 3

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| runtime | script | - | completes | FAIL | build wrote no artifact |
| allocations | guest allocator calls per iteration | unknown | zero in loops, at most one in a chain | N/A | requires checked audit runtime event counters |
| size-startup-heap | tiny program, release Wasm size | 5161 B | ≤ 2048 B | FAIL | benchmarks: fib 5148 B, sum 5061 B, string-build 7736 B, map 9428 B, sort 13093 B |
| size-startup-heap | tiny program, start to first output | 1.0 ms | ≤ 5.0 ms | PASS | release build, run as a native executable |
| size-startup-heap | peak RSS above baseline, map: hd / Node | 0.41x | ≤ 2.00x | PASS | process RSS above empty program: hd 5.8 MB, Node 14.2 MB. Guest heap unavailable. |
| size-startup-heap | peak RSS above baseline, string-build: hd / Node | 0.14x | ≤ 2.00x | PASS | process RSS above empty program: hd 2.8 MB, Node 20.1 MB. Guest heap unavailable. |
| host-call-overhead | Console println, per call | 0.79 µs | ≤ 1.0 µs | PASS | 100000 calls including I/O, less baseline; release build, run as a native executable Timing change ≤10%: noise. |
| host-call-overhead | Fs read_text!, per call | 6.3 µs | ≤ 10 µs | PASS | 10000 calls including I/O, less baseline; release build, run as a native executable Timing change ≤10%: noise. |
| host-call-overhead | serde boundary (list_dir!), per call | 13 µs | ≤ 5.0 µs | FAIL | 10000 calls including I/O, less baseline; release build, run as a native executable |
| suspension-overhead | await of a ready value, per await | noise | ≤ 100 ns | N/A | no positive median difference from the empty loop |
| suspension-overhead | all! of two ready tasks, throughput | 28.6M/s | ≥ 1.0M/s | PASS | 70 ns per iteration; release build, run as a native executable |
| suspension-overhead | race! of two ready tasks, throughput | 22.2M/s | ≥ 1.0M/s | PASS | 90 ns per iteration; release build, run as a native executable |
| serde-throughput | JSON encode, hd / Node MB/s | 0.68x | ≥ 0.50x | PASS | 7 paired ratios, p25 0.67x, p75 0.68x; hd 314 MB/s (45488 B document), Node 463 MB/s; HD work 415 ms over 3000 repetitions, Node batches ≥500 ms; release build, run as a native executable |
| serde-throughput | JSON decode, hd / Node MB/s | 0.93x | ≥ 0.50x | PASS | 7 paired ratios, p25 0.92x, p75 0.94x; hd 157 MB/s (45488 B document), Node 168 MB/s; HD work 522 ms over 1890 repetitions, Node batches ≥500 ms; release build, run as a native executable |
| text-throughput | string build, hd / Node MB/s | 5.16x | ≥ 0.50x | PASS | 7 paired ratios, p25 4.95x, p75 5.28x; hd 761 MB/s (1088890 B document), Node 149 MB/s; HD work 491 ms over 360 repetitions, Node batches ≥500 ms; release build, run as a native executable |
| text-throughput | split, hd / Node MB/s | 1.78x | ≥ 0.50x | PASS | 7 paired ratios, p25 1.77x, p75 1.81x; hd 528 MB/s (1088890 B document), Node 296 MB/s; HD work 531 ms over 270 repetitions, Node batches ≥500 ms; release build, run as a native executable |
| text-throughput | regex find_all, hd / Node MB/s | 1.55x | ≥ 0.50x | PASS | 7 paired ratios, p25 1.53x, p75 1.58x; hd 158 MB/s (1088890 B document), Node 102 MB/s; HD work 527 ms over 80 repetitions, Node batches ≥500 ms; release build, run as a native executable |
| dead-code | Wasm bytes per 1,000 lines | 8031 B | ≤ 10240 B | PASS | 15219 B at 1075 lines, 87510 B at 10076 lines; release build, run as hd FILE.wasm |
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

- [2027-01-02T18](daily/2027-01-02T18.json)
- [2027-01-02T04](daily/2027-01-02T04.json)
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
