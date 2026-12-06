# Daily goal metrics

Finished: 2026-12-06T20:36:54.363Z. Commit: f7e77110d0349823881e783a1acb83fe738f1634.
Machine: ubuntu-latest, 4 CPUs (AMD EPYC 9V45 96-Core Processor).
Compiler: target/dist/hd.

299 passed, 19 failed, 0 n/a.

Timing movements of 10% or less are flagged as noise, not regressions.

## Changed since the previous run

- edit-latency: p95 check after an edit: pass 24 ms → pass 27 ms
- cold-check: median cold check, 10k lines: pass 126 ms → pass 139 ms
- fmt: hd fmt, 10k lines: pass 23 ms → pass 18 ms
- check-cost: checked run time / unchecked run time: fail 2.09x → fail 2.30x
- dev-speed: worst case dev / optimized: pass 2.92x → pass 3.70x
- startup: hd check empty.hd, just written: wall time: pass 3.0 ms → pass 4.0 ms
- concurrency: total CPU growth exponent, N = 1 to 16: pass 0.62 → pass 0.53
- integration-test-perf: total time growth in programs: pass 0.748 → pass 0.629
- runtime: fib: hd / Node: pass 0.75x → pass 0.64x
- runtime: string-build: hd / Node: pass 0.52x → pass 0.58x
- runtime: sort: hd / Node: pass 0.44x → pass 0.39x
- allocations: counted loop, bytes per iteration: n/a - → pass 0.00 B/iter
- allocations: list loop, bytes per iteration: n/a - → pass 0.00 B/iter
- allocations: map loop, bytes per iteration: n/a - → pass 0.00 B/iter
- allocations: iterator chain, bytes per iteration: n/a - → pass 0.00 B/iter
- size-startup-heap: tiny program, release Wasm size: n/a - → fail 4961 B
- size-startup-heap: tiny program, start to first output: pass 4.0 ms → pass 2.0 ms
- size-startup-heap: peak heap, map: hd / Node: pass 0.57x → pass 0.51x
- size-startup-heap: peak heap, string-build: hd / Node: pass 0.18x → pass 0.12x
- suspension-overhead: await of a ready value, per await: pass 5.0 ns → pass 0.00 ns
- suspension-overhead: all! of two ready tasks, throughput: pass 22.2M/s → pass 14.3M/s
- suspension-overhead: race! of two ready tasks, throughput: pass 16.0M/s → pass 11.4M/s
- serde-throughput: JSON decode, hd / Node MB/s: fail 0.16x → fail 0.18x
- text-throughput: string build, hd / Node MB/s: pass 3.19x → pass 1.78x
- text-throughput: split, hd / Node MB/s: pass 1.44x → pass 1.12x
- text-throughput: regex find_all, hd / Node MB/s: fail 0.46x → fail 0.38x
- dead-code: Wasm bytes per 1,000 lines: fail - → pass 5405 B
- dead-code: no unused std in the program: fail - → pass none

## Pillar 1

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| edit-latency | p50 check after an edit | 25 ms | ≤ 50 ms | PASS | Timing change ≤10%: noise. |
| edit-latency | p95 check after an edit | 27 ms | ≤ 200 ms | PASS |  |
| cold-check | median cold check, 10k lines | 139 ms | ≤ 1000 ms | PASS |  |
| test-latency | median edit-then-test | 71 ms | ≤ 300 ms | PASS | Timing change ≤10%: noise. |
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
| pathological | overlapping-from: time at 4x | 85 ms | ≤ 2000 ms | PASS |  |
| pathological | overlapping-from: peak RSS at 4x | 93.3 MB | ≤ 200.0 MB | PASS |  |
| pathological | overlapping-from: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 80.0 → 85.0 ms, start-up 73.0 ms |
| pathological | deep-blocks: time at 4x | 76 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | deep-blocks: peak RSS at 4x | 83.3 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-blocks: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 72.0 → 76.0 ms, start-up 73.0 ms |
| pathological | deep-parens: time at 4x | 72 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | deep-parens: peak RSS at 4x | 86.7 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-parens: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 71.0 → 72.0 ms, start-up 73.0 ms |
| pathological | method-chain: time at 4x | 73 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | method-chain: peak RSS at 4x | 91.3 MB | ≤ 200.0 MB | PASS |  |
| pathological | method-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 75.0 → 73.0 ms, start-up 73.0 ms |
| pathological | iterator-chain: time at 4x | 78 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | iterator-chain: peak RSS at 4x | 85.0 MB | ≤ 200.0 MB | PASS |  |
| pathological | iterator-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 70.0 → 78.0 ms, start-up 73.0 ms |
| pathological | wide-list-literal: time at 4x | 84 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | wide-list-literal: peak RSS at 4x | 91.5 MB | ≤ 200.0 MB | PASS |  |
| pathological | wide-list-literal: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 71.0 → 84.0 ms, start-up 73.0 ms |
| pathological | large-enum-match: time at 4x | 74 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | large-enum-match: peak RSS at 4x | 90.6 MB | ≤ 200.0 MB | PASS |  |
| pathological | large-enum-match: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 89.0 → 74.0 ms, start-up 73.0 ms |
| pathological | deep-generic: time at 4x | 84 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | deep-generic: peak RSS at 4x | 83.3 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-generic: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 72.0 → 84.0 ms, start-up 73.0 ms |
| pathological | question-chain: time at 4x | 76 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | question-chain: peak RSS at 4x | 90.2 MB | ≤ 200.0 MB | PASS |  |
| pathological | question-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 74.0 → 76.0 ms, start-up 73.0 ms |
| pathological | big-file: time at 4x | 131 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | big-file: peak RSS at 4x | 122.4 MB | ≤ 200.0 MB | PASS |  |
| pathological | big-file: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 99.0 → 131.0 ms, start-up 73.0 ms |
| scale | fn-items check | 4.04x | ≤ 5x | PASS | hashes 167925 → 679041 (4.04x, limit 5.00x) |
| scale | fn-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 24500 → 98000 (4.00x, limit 5.00x) |
| scale | fn-items build | 4.02x | ≤ 5x | PASS | hashes 527552 → 2119268 (4.02x, limit 5.00x) |
| scale | bang-chain check | 4.04x | ≤ 5x | PASS | hashes 162393 → 656360 (4.04x, limit 5.00x) |
| scale | bang-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 20500 → 82000 (4.00x, limit 5.00x) |
| scale | bang-chain build | 4.02x | ≤ 5x | PASS | hashes 494684 → 1990406 (4.02x, limit 5.00x) |
| scale | struct-items check | 4.07x | ≤ 5x | PASS | hashes 168051 → 683191 (4.07x, limit 5.00x) |
| scale | struct-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 48000 → 192000 (4.00x, limit 5.00x) |
| scale | struct-items build | 4.01x | ≤ 5x | PASS | hashes 692784 → 2775208 (4.01x, limit 5.00x) |
| scale | enum-items check | 4.07x | ≤ 5x | PASS | hashes 446466 → 1817505 (4.07x, limit 5.00x) |
| scale | enum-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 94000 → 376000 (4.00x, limit 5.00x) |
| scale | enum-items build | 4.03x | ≤ 5x | PASS | hashes 1449074 → 5836471 (4.03x, limit 5.00x) |
| scale | trait-items check | 4.04x | ≤ 5x | PASS | hashes 831338 → 3357409 (4.04x, limit 5.00x) |
| scale | trait-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 90000 → 360000 (4.00x, limit 5.00x) |
| scale | trait-items build | 4.03x | ≤ 5x | PASS | hashes 1795043 → 7236203 (4.03x, limit 5.00x) |
| scale | impl-methods check | 4.13x | ≤ 5x | PASS | hashes 236776 → 977012 (4.13x, limit 5.00x) |
| scale | impl-methods fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 34000 → 136000 (4.00x, limit 5.00x) |
| scale | impl-methods build | 4.05x | ≤ 5x | PASS | hashes 763598 → 3091288 (4.05x, limit 5.00x) |
| scale | traits-of-one-struct check | 4.07x | ≤ 5x | PASS | hashes 598736 → 2436779 (4.07x, limit 5.00x) |
| scale | traits-of-one-struct fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 58500 → 234000 (4.00x, limit 5.00x) |
| scale | traits-of-one-struct build | 4.05x | ≤ 5x | PASS | hashes 1181825 → 4785498 (4.05x, limit 5.00x) |
| scale | impls-of-one-trait check | 4.04x | ≤ 5x | PASS | hashes 531692 → 2150099 (4.04x, limit 5.00x) |
| scale | impls-of-one-trait fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 58500 → 234000 (4.00x, limit 5.00x) |
| scale | impls-of-one-trait build | 4.03x | ≤ 5x | PASS | hashes 1501426 → 6045571 (4.03x, limit 5.00x) |
| scale | operator-impls check | 4.04x | ≤ 5x | PASS | hashes 656477 → 2649594 (4.04x, limit 5.00x) |
| scale | operator-impls fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 92000 → 368000 (4.00x, limit 5.00x) |
| scale | operator-impls build | 4.02x | ≤ 5x | PASS | hashes 1547147 → 6222849 (4.02x, limit 5.00x) |
| scale | derive-items check | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | derive-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 82000 → 328000 (4.00x, limit 5.00x) |
| scale | derive-items build | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | dyn-values check | 4.03x | ≤ 5x | PASS | hashes 719253 → 2895989 (4.03x, limit 5.00x) |
| scale | dyn-values fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 62000 → 248000 (4.00x, limit 5.00x) |
| scale | dyn-values build | 4.02x | ≤ 5x | PASS | hashes 2263195 → 9094097 (4.02x, limit 5.00x) |
| scale | consts check | 4.08x | ≤ 5x | PASS | hashes 45818 → 186863 (4.08x, limit 5.00x) |
| scale | consts fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | consts build | 4.00x | ≤ 5x | PASS | hashes 280187 → 1121520 (4.00x, limit 5.00x) |
| scale | local-items check | 4.06x | ≤ 5x | PASS | hashes 499371 → 2025043 (4.06x, limit 5.00x) |
| scale | local-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 79500 → 318000 (4.00x, limit 5.00x) |
| scale | local-items build | 4.03x | ≤ 5x | PASS | hashes 1381676 → 5564723 (4.03x, limit 5.00x) |
| scale | syntax-items check | 4.00x | ≤ 5x | PASS | item_body_checks 1700 → 6800 (4.00x, limit 5.00x) |
| scale | syntax-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 319800 → 1279200 (4.00x, limit 5.00x) |
| scale | syntax-items build | 4.00x | ≤ 5x | PASS | item_body_checks 1700 → 6800 (4.00x, limit 5.00x) |
| scale | struct-chain check | 4.07x | ≤ 5x | PASS | hashes 126227 → 513224 (4.07x, limit 5.00x) |
| scale | struct-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 21000 → 84000 (4.00x, limit 5.00x) |
| scale | struct-chain-values check | 4.04x | ≤ 5x | PASS | hashes 99700 → 403020 (4.04x, limit 5.00x) |
| scale | struct-chain-values fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | struct-chain-values build | 4.00x | ≤ 5x | PASS | scope_probes 4900 → 19600 (4.00x, limit 5.00x) |
| scale | modules check | 4.01x | ≤ 5x | PASS | hashes 814895 → 3269306 (4.01x, limit 5.00x) |
| scale | modules fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 36000 → 144000 (4.00x, limit 5.00x) |
| scale | modules build | 4.02x | ≤ 5x | PASS | hashes 1179715 → 4747751 (4.02x, limit 5.00x) |
| scale | use-names check | 4.02x | ≤ 5x | PASS | hashes 174091 → 699367 (4.02x, limit 5.00x) |
| scale | use-names fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 36000 → 144000 (4.00x, limit 5.00x) |
| scale | use-names build | 4.01x | ≤ 5x | PASS | hashes 534044 → 2141167 (4.01x, limit 5.00x) |
| scale | generic-fns check | 4.00x | ≤ 5x | PASS | scope_probes 9500 → 38000 (4.00x, limit 5.00x) |
| scale | generic-fns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 41500 → 166000 (4.00x, limit 5.00x) |
| scale | generic-fns build | 4.00x | ≤ 5x | PASS | hashes 942667 → 3774231 (4.00x, limit 5.00x) |
| scale | generic-params check | 4.00x | ≤ 5x | PASS | scope_probes 800 → 3200 (4.00x, limit 5.00x) |
| scale | generic-params fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 2500 → 10000 (4.00x, limit 5.00x) |
| scale | generic-params build | 4.15x | ≤ 5x | PASS | hashes 24171 → 100413 (4.15x, limit 5.00x) |
| scale | param-bounds check | 4.02x | ≤ 5x | PASS | hashes 48810 → 196208 (4.02x, limit 5.00x) |
| scale | param-bounds fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 7100 → 28400 (4.00x, limit 5.00x) |
| scale | param-bounds build | 4.12x | ≤ 5x | PASS | hashes 58043 → 239091 (4.12x, limit 5.00x) |
| scale | type-defaults check | 4.00x | ≤ 5x | PASS | hashes 1021383 → 4089477 (4.00x, limit 5.00x) |
| scale | type-defaults fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 118000 → 472000 (4.00x, limit 5.00x) |
| scale | type-defaults build | 4.02x | ≤ 5x | PASS | hashes 2115615 → 8505727 (4.02x, limit 5.00x) |
| scale | alias-chain check | 4.00x | ≤ 5x | PASS | scope_probes 6000 → 24000 (4.00x, limit 5.00x) |
| scale | alias-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 9200 → 36800 (4.00x, limit 5.00x) |
| scale | alias-chain build | 4.00x | ≤ 5x | PASS | scope_probes 6000 → 24000 (4.00x, limit 5.00x) |
| scale | row-chain check | 4.04x | ≤ 5x | PASS | hashes 193711 → 782059 (4.04x, limit 5.00x) |
| scale | row-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 35000 → 140000 (4.00x, limit 5.00x) |
| scale | row-chain build | 4.02x | ≤ 5x | PASS | hashes 582331 → 2340126 (4.02x, limit 5.00x) |
| scale | row-traits check | 4.00x | ≤ 5x | PASS | scope_probes 2200 → 8800 (4.00x, limit 5.00x) |
| scale | row-traits fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 7400 → 29600 (4.00x, limit 5.00x) |
| scale | row-traits build | 4.00x | ≤ 5x | PASS | scope_probes 2200 → 8800 (4.00x, limit 5.00x) |
| scale | closures check | 4.00x | ≤ 5x | PASS | scope_probes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | closures fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 28000 → 112000 (4.00x, limit 5.00x) |
| scale | closures build | 4.00x | ≤ 5x | PASS | scope_probes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | generic-local-fns check | 4.04x | ≤ 5x | PASS | hashes 215899 → 872657 (4.04x, limit 5.00x) |
| scale | generic-local-fns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 42000 → 168000 (4.00x, limit 5.00x) |
| scale | generic-local-fns build | 4.01x | ≤ 5x | PASS | hashes 1119628 → 4491121 (4.01x, limit 5.00x) |
| scale | let-statements check | 4.13x | ≤ 5x | PASS | hashes 32518 → 134439 (4.13x, limit 5.00x) |
| scale | let-statements fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 20000 → 80000 (4.00x, limit 5.00x) |
| scale | let-statements build | 4.11x | ≤ 5x | PASS | hashes 280044 → 1149719 (4.11x, limit 5.00x) |
| scale | matches check | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | matches fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 47000 → 188000 (4.00x, limit 5.00x) |
| scale | matches build | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | enum-arms check | 4.17x | ≤ 5x | PASS | hashes 52568 → 219456 (4.17x, limit 5.00x) |
| scale | enum-arms fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 22500 → 90000 (4.00x, limit 5.00x) |
| scale | enum-arms build | 4.03x | ≤ 5x | PASS | hashes 218374 → 880693 (4.03x, limit 5.00x) |
| scale | tuple-patterns check | 4.02x | ≤ 5x | PASS | hashes 89398 → 359751 (4.02x, limit 5.00x) |
| scale | tuple-patterns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 27500 → 110000 (4.00x, limit 5.00x) |
| scale | tuple-patterns build | 4.01x | ≤ 5x | PASS | hashes 447059 → 1791079 (4.01x, limit 5.00x) |
| scale | range-patterns check | 4.04x | ≤ 5x | PASS | hashes 227324 → 917253 (4.04x, limit 5.00x) |
| scale | range-patterns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 59000 → 236000 (4.00x, limit 5.00x) |
| scale | range-patterns build | 4.01x | ≤ 5x | PASS | hashes 913149 → 3661759 (4.01x, limit 5.00x) |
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
| scale | interpolation build | 4.03x | ≤ 5x | PASS | hashes 4438312 → 17905910 (4.03x, limit 5.00x) |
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
| scale | generic-nest check | 4.31x | ≤ 5x | PASS | hashes 1589 → 6841 (4.31x, limit 5.00x) |
| scale | generic-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-nest build | 4.55x | ≤ 5x | PASS | hashes 6616 → 30121 (4.55x, limit 5.00x) |
| scale | paren-nest check | 3.67x | ≤ 5x | PASS | allocs 328 → 1203 (3.67x, limit 5.00x) |
| scale | paren-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | paren-nest build | 3.80x | ≤ 5x | PASS | allocs 881 → 3345 (3.80x, limit 5.00x) |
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
| scale | call-nest check | 3.82x | ≤ 5x | PASS | hashes 529 → 2019 (3.82x, limit 5.00x) |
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
| fmt | hd fmt, 10k lines | 18 ms | ≤ 200 ms | PASS |  |
| fmt | second hd fmt changes nothing | no change | idempotent | PASS |  |
| check-cost | checked run time / unchecked run time | 2.30x | ≤ 1.30x | FAIL | median of 7 interleaved paired ratios; checked 229 ms, unchecked 101 ms |
| dev-speed | geomean dev / optimized | 1.56x | ≤ 4.00x | PASS | fib 1.04x, sum 0.91x, string-build 2.18x, map 1.22x, sort 3.70x |
| dev-speed | worst case dev / optimized | 3.70x | ≤ 10.00x | PASS | sort |

## Pillar 2

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| resources | warm check, 10k lines: CPU time | 0.0 ms | ≤ 200 ms | PASS |  |
| resources | warm check, 10k lines: peak RSS | 25.7 MB | ≤ 50.0 MB | PASS |  |
| resources | check, small, cold | 0.11 CPU-s, 87.7 MB | completes ≤ 30 s | PASS | wall 79 ms |
| resources | check, small, warm | 0.00 CPU-s, 26.2 MB | completes ≤ 30 s | PASS | wall 5.0 ms |
| resources | test, small, cold | 0.63 CPU-s, 179.8 MB | completes ≤ 30 s | PASS | wall 349 ms |
| resources | test, small, warm | 0.00 CPU-s, 44.4 MB | completes ≤ 30 s | PASS | wall 14 ms |
| resources | build, small, cold | 0.54 CPU-s, 160.6 MB | completes ≤ 30 s | PASS | wall 304 ms |
| resources | build, small, warm | 0.00 CPU-s, 26.2 MB | completes ≤ 30 s | PASS | wall 6.0 ms |
| resources | check, 10k, cold | 0.24 CPU-s, 125.2 MB | completes ≤ 30 s | PASS | wall 140 ms |
| resources | check, 10k, warm | 0.00 CPU-s, 25.7 MB | completes ≤ 30 s | PASS | wall 6.0 ms |
| resources | test, 10k, cold | 1.02 CPU-s, 231.8 MB | completes ≤ 30 s | PASS | wall 603 ms |
| resources | test, 10k, warm | 0.04 CPU-s, 63.4 MB | completes ≤ 30 s | PASS | wall 33 ms |
| resources | build, 10k, cold | 0.57 CPU-s, 158.6 MB | completes ≤ 30 s | PASS | wall 321 ms |
| resources | build, 10k, warm | 0.00 CPU-s, 26.1 MB | completes ≤ 30 s | PASS | wall 6.0 ms |
| resources | check, 50k, cold | 0.80 CPU-s, 276.1 MB | completes ≤ 150 s | PASS | wall 440 ms |
| resources | check, 50k, warm | 0.00 CPU-s, 32.1 MB | completes ≤ 150 s | PASS | wall 10 ms |
| resources | test, 50k, cold | 2.52 CPU-s, 442.0 MB | completes ≤ 150 s | PASS | wall 1565 ms |
| resources | test, 50k, warm | 0.16 CPU-s, 118.2 MB | completes ≤ 150 s | PASS | wall 101 ms |
| resources | build, 50k, cold | 0.59 CPU-s, 170.5 MB | completes ≤ 150 s | PASS | wall 330 ms |
| resources | build, 50k, warm | 0.00 CPU-s, 32.2 MB | completes ≤ 150 s | PASS | wall 9.0 ms |
| long-session | RSS growth, REPL inputs 100 to 1000 | 707.7 MB | ≤ 22.0 MB | FAIL | RSS 137.3 MB at input 100, 845.0 MB at input 1000; build per input 83 ms at 50, 892 ms at 1000; 4 KiB pages |
| startup | hd --version: wall time | 2.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: peak RSS | 9.7 MB | ≤ 10.0 MB | PASS |  |
| startup | hd check empty.hd, just written: wall time | 4.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: peak RSS | 16.9 MB | ≤ 10.0 MB | FAIL |  |
| startup | hd check empty.hd, settled: wall time | 3.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: peak RSS | 16.8 MB | ≤ 10.0 MB | FAIL |  |
| concurrency | p95 latency at N = 4 vs N = 1 | 1.61x | ≤ 1.50x | FAIL | p95 72 ms at N = 1; 4 cores; total CPU 200 ms |
| concurrency | p95 latency at N = 16 vs N = 1 | 3.19x | ≤ 6.00x | PASS | p95 72 ms at N = 1; 4 cores; total CPU 480 ms |
| concurrency | total CPU growth exponent, N = 1 to 16 | 0.53 | &lt; 1.00 (sublinear) | PASS | 110 ms at N = 1, 480 ms at N = 16 |
| disk | artifacts per worktree | 0.0 MB | ≤ 10.0 MB | PASS | 10 files; HD_CACHE 18.2 MB, shared per user, not counted |
| disk | toolchain, once per machine | 35.6 MB | recorded, no target | PASS | toolchain files: /home/runner/work/hd-lang/hd-lang/target/dist/hd |
| parallel-speedup | speedup, 50k lines, 4 threads vs 1 | 2.22x | ≥ 2.40x | FAIL | by --jobs |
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
| proptest-perf | property cases per second | 140k/s | ≥ 100k/s | PASS | 6000 extra cases took 43 ms; hd test, median of 3 |
| proptest-perf | time to shrink a known failure | 2.0 ms | ≤ 1000 ms | PASS | shrink=500 minus shrink=0, median of 3 |
| unit-test-perf | 1,000 unit tests, warm | 40 ms | ≤ 1000 ms | PASS | the run reports 1000 of 1000 passed Timing change ≤10%: noise. |
| unit-test-perf | overhead per unit test | 0.0 ms | ≤ 1.0 ms | PASS | 100 tests: 15 ms |
| integration-test-perf | setup per integration test program | 0.9 ms | ≤ 20 ms | PASS | 10 programs: 21 ms for 21 tests, 1.0 ms per test |
| integration-test-perf | total time growth in programs | 0.629 | exponent &lt; 1 (sublinear) | PASS | beyond the 0-program run: 4.0 ms at 2, 11 ms at 10 programs |
| integration-test-perf | cost per doc test | 3.1 ms | ≤ 20 ms | PASS | 10 doc tests: 41 ms; the run reports 11 of 11 passed Timing change ≤10%: noise. |
| runtime | geomean hd / Node | 0.41x | ≤ 1.50x | PASS | 5 cases |
| runtime | fib: hd / Node | 0.64x | ≤ 3.00x | PASS | hd 3.1 ms (p10 3.0, p90 3.2), Node 4.9 ms, Python 47 ms; release build, run as hd FILE.cwasm |
| runtime | sum: hd / Node | 0.13x | ≤ 3.00x | PASS | hd 4.5 ms (p10 4.4, p90 4.8), Node 35 ms, Python 149 ms; release build, run as hd FILE.cwasm |
| runtime | string-build: hd / Node | 0.58x | ≤ 3.00x | PASS | hd 2.0 ms (p10 2.0, p90 2.0), Node 3.4 ms, Python 7.5 ms; release build, run as hd FILE.cwasm |
| runtime | map: hd / Node | 0.61x | ≤ 3.00x | PASS | hd 2.7 ms (p10 2.7, p90 2.8), Node 4.4 ms, Python 10 ms; release build, run as hd FILE.cwasm |
| runtime | sort: hd / Node | 0.39x | ≤ 3.00x | PASS | hd 5.2 ms (p10 5.2, p90 5.5), Node 13 ms, Python 9.4 ms; release build, run as hd FILE.cwasm |
| allocations | counted loop, bytes per iteration | 0.00 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | list loop, bytes per iteration | 0.00 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | map loop, bytes per iteration | 0.00 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | iterator chain, bytes per iteration | 0.00 B/iter | ≤ 1 allocation (≤ 32 B/iter) | PASS | release build, run as hd FILE.wasm |
| size-startup-heap | tiny program, release Wasm size | 4961 B | ≤ 2048 B | FAIL | benchmarks: fib 4662 B, sum 4435 B, string-build 7804 B, map 6531 B, sort 12804 B |
| size-startup-heap | tiny program, start to first output | 2.0 ms | ≤ 5.0 ms | PASS | release build, run as hd FILE.cwasm |
| size-startup-heap | peak heap, map: hd / Node | 0.51x | ≤ 2.00x | PASS | hd +6.9 MB, Node +13.7 MB over an empty program |
| size-startup-heap | peak heap, string-build: hd / Node | 0.12x | ≤ 2.00x | PASS | hd +2.4 MB, Node +19.6 MB over an empty program |
| host-call-overhead | Console println, per call | 2.0 µs | ≤ 1.0 µs | FAIL | 100000 calls; release build, run as hd FILE.cwasm Timing change ≤10%: noise. |
| host-call-overhead | Fs read_text!, per call | 7.2 µs | ≤ 10 µs | PASS | 10000 calls; release build, run as hd FILE.cwasm Timing change ≤10%: noise. |
| host-call-overhead | serde boundary (list_dir!), per call | 14 µs | ≤ 5.0 µs | FAIL | 10000 calls; release build, run as hd FILE.cwasm Timing change ≤10%: noise. |
| suspension-overhead | await of a ready value, per await | 0.00 ns | ≤ 100 ns | PASS | 0.00 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | all! of two ready tasks, throughput | 14.3M/s | ≥ 1.0M/s | PASS | 140 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | race! of two ready tasks, throughput | 11.4M/s | ≥ 1.0M/s | PASS | 175 ns per iteration; release build, run as hd FILE.cwasm |
| serde-throughput | JSON encode, hd / Node MB/s | 0.19x | ≥ 0.50x | FAIL | median of 7 interleaved paired ratios; hd 164 MB/s (45488 B document), Node 883 MB/s; HD work 364 ms over 1380 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| serde-throughput | JSON decode, hd / Node MB/s | 0.18x | ≥ 0.50x | FAIL | median of 7 interleaved paired ratios; hd 62 MB/s (45488 B document), Node 346 MB/s; HD work 479 ms over 690 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | string build, hd / Node MB/s | 1.78x | ≥ 0.50x | PASS | median of 7 interleaved paired ratios; hd 505 MB/s (1088890 B document), Node 284 MB/s; HD work 494 ms over 240 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | split, hd / Node MB/s | 1.12x | ≥ 0.50x | PASS | median of 7 interleaved paired ratios; hd 692 MB/s (1088890 B document), Node 620 MB/s; HD work 375 ms over 250 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | regex find_all, hd / Node MB/s | 0.38x | ≥ 0.50x | FAIL | median of 7 interleaved paired ratios; hd 76 MB/s (1088890 B document), Node 197 MB/s; HD work 549 ms over 40 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| dead-code | Wasm bytes per 1,000 lines | 5405 B | ≤ 10240 B | PASS | 11596 B at 1075 lines, 60248 B at 10076 lines; release build, run as hd FILE.wasm |
| dead-code | no unused std in the program | none | none | PASS | 894 B either way; checked sizes, and import and export names |
| long-run-memory | RSS growth after warm-up, 1 min | 0.0 MB | ≤ 10.0 MB | PASS | 21520000 requests; RSS 29.3 MB after warm-up, 29.3 MB at the end; release build, run as hd FILE.cwasm |

## Correctness gate

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| conformance | pass rate, known failures excluded | 100.0% | ≥ 100.0% | PASS | 10144 of 10144 unlisted cases passed |
| conformance | listed known failures | 0 | ≤ 0 | PASS | KNOWN_FAILURES.tsv |
| incremental-soundness | incremental equals clean, after each edit | 100.0% | ≥ 100.0% | PASS | 20 of 20 runs matched over 16 edits |

## Recent runs

- [2026-12-06T20](daily/2026-12-06T20.json)
- [2026-12-06T04](daily/2026-12-06T04.json)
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
