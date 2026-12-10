# Daily goal metrics

Finished: 2026-12-10T03:07:16.486Z. Commit: 5eaa743c18e5d0285a2c9c1c309a79117892b162.
Machine: ubuntu-latest, 4 CPUs (AMD EPYC 9V74 80-Core Processor).
Compiler: target/dist/hd.

299 passed, 19 failed, 0 n/a.

Timing movements of 10% or less are flagged as noise, not regressions.

## Changed since the previous run

- edit-latency: p95 check after an edit: pass 36 ms → pass 31 ms
- fmt: hd fmt, 10k lines: pass 21 ms → pass 24 ms
- check-cost: checked run time / unchecked run time: fail 2.35x → fail 2.65x
- startup: hd --version: wall time: pass 3.0 ms → pass 2.0 ms
- startup: hd check empty.hd, settled: wall time: pass 3.0 ms → pass 4.0 ms
- proptest-perf: property cases per second: pass 130k/s → pass 100k/s
- proptest-perf: time to shrink a known failure: pass 0.0 ms → pass 5.0 ms
- unit-test-perf: 1,000 unit tests, warm: pass 40 ms → pass 47 ms
- integration-test-perf: setup per integration test program: pass 0.9 ms → pass 1.0 ms
- integration-test-perf: total time growth in programs: pass 0.348 → pass 0.468
- integration-test-perf: cost per doc test: pass 3.9 ms → pass 4.4 ms
- runtime: geomean hd / Node: pass 0.28x → pass 0.25x
- runtime: sum: hd / Node: pass 0.08x → pass 0.06x
- runtime: string-build: hd / Node: pass 0.18x → pass 0.16x
- runtime: map: hd / Node: pass 0.50x → pass 0.56x
- runtime: sort: hd / Node: pass 0.31x → pass 0.24x
- allocations: counted loop, bytes per iteration: pass 0.02 B/iter → pass 0.00 B/iter
- allocations: map loop, bytes per iteration: pass 0.00 B/iter → pass 0.02 B/iter
- host-call-overhead: Console println, per call: fail 1.1 µs → fail 2.9 µs
- host-call-overhead: Fs read_text!, per call: pass 2.9 µs → pass 9.1 µs
- host-call-overhead: serde boundary (list_dir!), per call: fail 6.8 µs → fail 16 µs
- suspension-overhead: await of a ready value, per await: pass 5.0 ns → pass 0.00 ns
- suspension-overhead: all! of two ready tasks, throughput: pass 21.1M/s → pass 13.3M/s
- suspension-overhead: race! of two ready tasks, throughput: pass 13.3M/s → pass 9.3M/s
- serde-throughput: JSON decode, hd / Node MB/s: fail 0.24x → fail 0.20x
- text-throughput: split, hd / Node MB/s: pass 1.87x → pass 1.35x

## Pillar 1

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| edit-latency | p50 check after an edit | 28 ms | ≤ 50 ms | PASS | Timing change ≤10%: noise. |
| edit-latency | p95 check after an edit | 31 ms | ≤ 200 ms | PASS |  |
| cold-check | median cold check, 10k lines | 177 ms | ≤ 1000 ms | PASS | Timing change ≤10%: noise. |
| test-latency | median edit-then-test | 85 ms | ≤ 300 ms | PASS | Timing change ≤10%: noise. |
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
| pathological | overlapping-from: time at 4x | 117 ms | ≤ 2000 ms | PASS |  |
| pathological | overlapping-from: peak RSS at 4x | 95.7 MB | ≤ 200.0 MB | PASS |  |
| pathological | overlapping-from: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 106.0 → 117.0 ms, start-up 107.0 ms |
| pathological | deep-blocks: time at 4x | 104 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | deep-blocks: peak RSS at 4x | 87.5 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-blocks: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 104.0 → 104.0 ms, start-up 107.0 ms |
| pathological | deep-parens: time at 4x | 99 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | deep-parens: peak RSS at 4x | 87.6 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-parens: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 104.0 → 99.0 ms, start-up 107.0 ms |
| pathological | method-chain: time at 4x | 108 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | method-chain: peak RSS at 4x | 91.7 MB | ≤ 200.0 MB | PASS |  |
| pathological | method-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 104.0 → 108.0 ms, start-up 107.0 ms |
| pathological | iterator-chain: time at 4x | 107 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | iterator-chain: peak RSS at 4x | 89.6 MB | ≤ 200.0 MB | PASS |  |
| pathological | iterator-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 111.0 → 107.0 ms, start-up 107.0 ms |
| pathological | wide-list-literal: time at 4x | 117 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | wide-list-literal: peak RSS at 4x | 94.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | wide-list-literal: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 102.0 → 117.0 ms, start-up 107.0 ms |
| pathological | large-enum-match: time at 4x | 102 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | large-enum-match: peak RSS at 4x | 93.4 MB | ≤ 200.0 MB | PASS |  |
| pathological | large-enum-match: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 100.0 → 102.0 ms, start-up 107.0 ms |
| pathological | deep-generic: time at 4x | 100 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | deep-generic: peak RSS at 4x | 87.5 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-generic: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 107.0 → 100.0 ms, start-up 107.0 ms |
| pathological | question-chain: time at 4x | 100 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | question-chain: peak RSS at 4x | 92.6 MB | ≤ 200.0 MB | PASS |  |
| pathological | question-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 106.0 → 100.0 ms, start-up 107.0 ms |
| pathological | big-file: time at 4x | 179 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | big-file: peak RSS at 4x | 131.4 MB | ≤ 200.0 MB | PASS |  |
| pathological | big-file: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 129.0 → 179.0 ms, start-up 107.0 ms |
| scale | fn-items check | 4.11x | ≤ 5x | PASS | hashes 165806 → 680641 (4.11x, limit 5.00x) |
| scale | fn-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 24500 → 98000 (4.00x, limit 5.00x) |
| scale | fn-items build | 4.04x | ≤ 5x | PASS | hashes 535765 → 2163679 (4.04x, limit 5.00x) |
| scale | bang-chain check | 4.11x | ≤ 5x | PASS | hashes 160392 → 658531 (4.11x, limit 5.00x) |
| scale | bang-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 20500 → 82000 (4.00x, limit 5.00x) |
| scale | bang-chain build | 4.05x | ≤ 5x | PASS | hashes 494312 → 2000637 (4.05x, limit 5.00x) |
| scale | struct-items check | 4.11x | ≤ 5x | PASS | hashes 166218 → 682985 (4.11x, limit 5.00x) |
| scale | struct-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 48000 → 192000 (4.00x, limit 5.00x) |
| scale | struct-items build | 4.01x | ≤ 5x | PASS | hashes 722857 → 2901926 (4.01x, limit 5.00x) |
| scale | enum-items check | 4.08x | ≤ 5x | PASS | hashes 445041 → 1815696 (4.08x, limit 5.00x) |
| scale | enum-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 94000 → 376000 (4.00x, limit 5.00x) |
| scale | enum-items build | 4.02x | ≤ 5x | PASS | hashes 1468738 → 5910044 (4.02x, limit 5.00x) |
| scale | trait-items check | 4.02x | ≤ 5x | PASS | hashes 835713 → 3363213 (4.02x, limit 5.00x) |
| scale | trait-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 90000 → 360000 (4.00x, limit 5.00x) |
| scale | trait-items build | 4.02x | ≤ 5x | PASS | hashes 1843682 → 7407356 (4.02x, limit 5.00x) |
| scale | impl-methods check | 4.15x | ≤ 5x | PASS | hashes 235193 → 976087 (4.15x, limit 5.00x) |
| scale | impl-methods fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 34000 → 136000 (4.00x, limit 5.00x) |
| scale | impl-methods build | 4.05x | ≤ 5x | PASS | hashes 778641 → 3155873 (4.05x, limit 5.00x) |
| scale | traits-of-one-struct check | 4.06x | ≤ 5x | PASS | hashes 599608 → 2434625 (4.06x, limit 5.00x) |
| scale | traits-of-one-struct fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 58500 → 234000 (4.00x, limit 5.00x) |
| scale | traits-of-one-struct build | 4.03x | ≤ 5x | PASS | hashes 1205218 → 4859602 (4.03x, limit 5.00x) |
| scale | impls-of-one-trait check | 4.07x | ≤ 5x | PASS | hashes 528499 → 2150977 (4.07x, limit 5.00x) |
| scale | impls-of-one-trait fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 58500 → 234000 (4.00x, limit 5.00x) |
| scale | impls-of-one-trait build | 4.03x | ≤ 5x | PASS | hashes 1536756 → 6196703 (4.03x, limit 5.00x) |
| scale | operator-impls check | 4.05x | ≤ 5x | PASS | hashes 654001 → 2646117 (4.05x, limit 5.00x) |
| scale | operator-impls fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 92000 → 368000 (4.00x, limit 5.00x) |
| scale | operator-impls build | 4.02x | ≤ 5x | PASS | hashes 1594820 → 6412698 (4.02x, limit 5.00x) |
| scale | derive-items check | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | derive-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 82000 → 328000 (4.00x, limit 5.00x) |
| scale | derive-items build | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | dyn-values check | 4.05x | ≤ 5x | PASS | hashes 715909 → 2897972 (4.05x, limit 5.00x) |
| scale | dyn-values fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 62000 → 248000 (4.00x, limit 5.00x) |
| scale | dyn-values build | 4.02x | ≤ 5x | PASS | hashes 2350741 → 9452194 (4.02x, limit 5.00x) |
| scale | consts check | 4.20x | ≤ 5x | PASS | hashes 44064 → 184968 (4.20x, limit 5.00x) |
| scale | consts fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | consts build | 4.02x | ≤ 5x | PASS | hashes 291451 → 1170654 (4.02x, limit 5.00x) |
| scale | local-items check | 4.07x | ≤ 5x | PASS | hashes 496747 → 2020455 (4.07x, limit 5.00x) |
| scale | local-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 79500 → 318000 (4.00x, limit 5.00x) |
| scale | local-items build | 4.02x | ≤ 5x | PASS | hashes 1395734 → 5616881 (4.02x, limit 5.00x) |
| scale | syntax-items check | 4.00x | ≤ 5x | PASS | item_body_checks 1900 → 7600 (4.00x, limit 5.00x) |
| scale | syntax-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 319800 → 1279200 (4.00x, limit 5.00x) |
| scale | syntax-items build | 4.00x | ≤ 5x | PASS | item_body_checks 1900 → 7600 (4.00x, limit 5.00x) |
| scale | struct-chain check | 4.16x | ≤ 5x | PASS | hashes 123746 → 514941 (4.16x, limit 5.00x) |
| scale | struct-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 21000 → 84000 (4.00x, limit 5.00x) |
| scale | struct-chain-values check | 4.09x | ≤ 5x | PASS | hashes 98041 → 400906 (4.09x, limit 5.00x) |
| scale | struct-chain-values fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | struct-chain-values build | 4.00x | ≤ 5x | PASS | scope_probes 4900 → 19600 (4.00x, limit 5.00x) |
| scale | modules check | 4.02x | ≤ 5x | PASS | hashes 811367 → 3262091 (4.02x, limit 5.00x) |
| scale | modules fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 36000 → 144000 (4.00x, limit 5.00x) |
| scale | modules build | 4.02x | ≤ 5x | PASS | hashes 1189027 → 4778836 (4.02x, limit 5.00x) |
| scale | use-names check | 4.10x | ≤ 5x | PASS | hashes 171167 → 701271 (4.10x, limit 5.00x) |
| scale | use-names fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 36000 → 144000 (4.00x, limit 5.00x) |
| scale | use-names build | 4.03x | ≤ 5x | PASS | hashes 541977 → 2185568 (4.03x, limit 5.00x) |
| scale | generic-fns check | 4.02x | ≤ 5x | PASS | hashes 270037 → 1085639 (4.02x, limit 5.00x) |
| scale | generic-fns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 41500 → 166000 (4.00x, limit 5.00x) |
| scale | generic-fns build | 4.01x | ≤ 5x | PASS | hashes 944819 → 3791687 (4.01x, limit 5.00x) |
| scale | generic-params check | 4.00x | ≤ 5x | PASS | scope_probes 800 → 3200 (4.00x, limit 5.00x) |
| scale | generic-params fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 2500 → 10000 (4.00x, limit 5.00x) |
| scale | generic-params build | 4.00x | ≤ 5x | PASS | scope_probes 800 → 3200 (4.00x, limit 5.00x) |
| scale | param-bounds check | 4.00x | ≤ 5x | PASS | scope_probes 1200 → 4800 (4.00x, limit 5.00x) |
| scale | param-bounds fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 7100 → 28400 (4.00x, limit 5.00x) |
| scale | param-bounds build | 4.00x | ≤ 5x | PASS | scope_probes 1200 → 4800 (4.00x, limit 5.00x) |
| scale | type-defaults check | 4.00x | ≤ 5x | PASS | scope_probes 31000 → 124000 (4.00x, limit 5.00x) |
| scale | type-defaults fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 118000 → 472000 (4.00x, limit 5.00x) |
| scale | type-defaults build | 4.01x | ≤ 5x | PASS | hashes 2178239 → 8736852 (4.01x, limit 5.00x) |
| scale | alias-chain check | 4.00x | ≤ 5x | PASS | hashes 110239 → 441296 (4.00x, limit 5.00x) |
| scale | alias-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 9200 → 36800 (4.00x, limit 5.00x) |
| scale | alias-chain build | 4.00x | ≤ 5x | PASS | scope_probes 6000 → 24000 (4.00x, limit 5.00x) |
| scale | row-chain check | 4.09x | ≤ 5x | PASS | hashes 191454 → 783974 (4.09x, limit 5.00x) |
| scale | row-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 35000 → 140000 (4.00x, limit 5.00x) |
| scale | row-chain build | 4.04x | ≤ 5x | PASS | hashes 582725 → 2353745 (4.04x, limit 5.00x) |
| scale | row-traits check | 4.00x | ≤ 5x | PASS | scope_probes 2200 → 8800 (4.00x, limit 5.00x) |
| scale | row-traits fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 7400 → 29600 (4.00x, limit 5.00x) |
| scale | row-traits build | 4.00x | ≤ 5x | PASS | scope_probes 2200 → 8800 (4.00x, limit 5.00x) |
| scale | closures check | 4.01x | ≤ 5x | PASS | hashes 157512 → 631495 (4.01x, limit 5.00x) |
| scale | closures fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 28000 → 112000 (4.00x, limit 5.00x) |
| scale | closures build | 4.00x | ≤ 5x | PASS | scope_probes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | generic-local-fns check | 4.10x | ≤ 5x | PASS | hashes 213782 → 875541 (4.10x, limit 5.00x) |
| scale | generic-local-fns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 42000 → 168000 (4.00x, limit 5.00x) |
| scale | generic-local-fns build | 4.02x | ≤ 5x | PASS | hashes 1169892 → 4703470 (4.02x, limit 5.00x) |
| scale | let-statements check | 4.09x | ≤ 5x | PASS | hashes 33079 → 135339 (4.09x, limit 5.00x) |
| scale | let-statements fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 20000 → 80000 (4.00x, limit 5.00x) |
| scale | let-statements build | 4.10x | ≤ 5x | PASS | hashes 280674 → 1150680 (4.10x, limit 5.00x) |
| scale | matches check | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | matches fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 47000 → 188000 (4.00x, limit 5.00x) |
| scale | matches build | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | enum-arms check | 4.28x | ≤ 5x | PASS | hashes 50829 → 217599 (4.28x, limit 5.00x) |
| scale | enum-arms fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 22500 → 90000 (4.00x, limit 5.00x) |
| scale | enum-arms build | 4.05x | ≤ 5x | PASS | hashes 217376 → 881268 (4.05x, limit 5.00x) |
| scale | tuple-patterns check | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | tuple-patterns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 27500 → 110000 (4.00x, limit 5.00x) |
| scale | tuple-patterns build | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | range-patterns check | 4.09x | ≤ 5x | PASS | hashes 224700 → 918368 (4.09x, limit 5.00x) |
| scale | range-patterns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 59000 → 236000 (4.00x, limit 5.00x) |
| scale | range-patterns build | 4.02x | ≤ 5x | PASS | hashes 928941 → 3737471 (4.02x, limit 5.00x) |
| scale | wide-struct check | 4.15x | ≤ 5x | PASS | hashes 39560 → 164180 (4.15x, limit 5.00x) |
| scale | wide-struct fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 27000 → 108000 (4.00x, limit 5.00x) |
| scale | wide-struct build | 4.01x | ≤ 5x | PASS | hashes 272234 → 1092642 (4.01x, limit 5.00x) |
| scale | call-args check | 4.15x | ≤ 5x | PASS | hashes 4156 → 17238 (4.15x, limit 5.00x) |
| scale | call-args fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 2400 → 9600 (4.00x, limit 5.00x) |
| scale | call-args build | 4.05x | ≤ 5x | PASS | hashes 23053 → 93368 (4.05x, limit 5.00x) |
| scale | binary-chain check | 4.00x | ≤ 5x | PASS | lexed_bytes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | binary-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | binary-chain build | 4.03x | ≤ 5x | PASS | hashes 36013 → 145193 (4.03x, limit 5.00x) |
| scale | interpolation check | 4.00x | ≤ 5x | PASS | lexed_bytes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | interpolation fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | interpolation build | 4.04x | ≤ 5x | PASS | hashes 4052808 → 16359846 (4.04x, limit 5.00x) |
| scale | list-literal check | 4.00x | ≤ 5x | PASS | join_work 500 → 2000 (4.00x, limit 5.00x) |
| scale | list-literal fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 6000 → 24000 (4.00x, limit 5.00x) |
| scale | list-literal build | 4.10x | ≤ 5x | PASS | hashes 62543 → 256654 (4.10x, limit 5.00x) |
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
| scale | option-nest build | 4.07x | ≤ 5x | PASS | hashes 13615 → 55455 (4.07x, limit 5.00x) |
| scale | list-type-nest check | 4.31x | ≤ 5x | PASS | hashes 1182 → 5090 (4.31x, limit 5.00x) |
| scale | list-type-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | list-type-nest build | 4.00x | ≤ 5x | PASS | hashes 6103 → 24405 (4.00x, limit 5.00x) |
| scale | generic-nest check | 4.32x | ≤ 5x | PASS | hashes 1581 → 6833 (4.32x, limit 5.00x) |
| scale | generic-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-nest build | 4.35x | ≤ 5x | PASS | hashes 7005 → 30439 (4.35x, limit 5.00x) |
| scale | paren-nest check | 3.58x | ≤ 5x | PASS | allocs 339 → 1213 (3.58x, limit 5.00x) |
| scale | paren-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | paren-nest build | 3.73x | ≤ 5x | PASS | allocs 897 → 3349 (3.73x, limit 5.00x) |
| scale | arith-nest check | 4.01x | ≤ 5x | PASS | hashes 419 → 1679 (4.01x, limit 5.00x) |
| scale | arith-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | arith-nest build | 4.11x | ≤ 5x | PASS | hashes 7225 → 29693 (4.11x, limit 5.00x) |
| scale | bool-nest check | 3.95x | ≤ 5x | PASS | hashes 377 → 1490 (3.95x, limit 5.00x) |
| scale | bool-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | bool-nest build | 4.26x | ≤ 5x | PASS | hashes 3473 → 14787 (4.26x, limit 5.00x) |
| scale | bit-nest check | 4.00x | ≤ 5x | PASS | lexed_bytes 512 → 2048 (4.00x, limit 5.00x) |
| scale | bit-nest fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 512 → 2048 (4.00x, limit 5.00x) |
| scale | bit-nest build | 4.15x | ≤ 5x | PASS | hashes 11142 → 46268 (4.15x, limit 5.00x) |
| scale | tuple-nest check | 4.07x | ≤ 5x | PASS | hashes 1910 → 7778 (4.07x, limit 5.00x) |
| scale | tuple-nest fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 336 → 1344 (4.00x, limit 5.00x) |
| scale | tuple-nest build | 4.00x | ≤ 5x | PASS | lexed_bytes 336 → 1344 (4.00x, limit 5.00x) |
| scale | tuple-nest-string check | 4.04x | ≤ 5x | PASS | hashes 1931 → 7801 (4.04x, limit 5.00x) |
| scale | tuple-nest-string fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 384 → 1536 (4.00x, limit 5.00x) |
| scale | tuple-nest-string build | 4.31x | ≤ 5x | PASS | control 406 → 1750 (4.31x, limit 5.00x) |
| scale | if-expr-nest check | 3.75x | ≤ 5x | PASS | hashes 361 → 1353 (3.75x, limit 5.00x) |
| scale | if-expr-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | if-expr-nest build | 3.84x | ≤ 5x | PASS | use_facts 728 → 2792 (3.84x, limit 5.00x) |
| scale | call-nest check | 3.85x | ≤ 5x | PASS | hashes 522 → 2012 (3.85x, limit 5.00x) |
| scale | call-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | call-nest build | 2.97x | ≤ 5x | PASS | use_facts 365 → 1085 (2.97x, limit 5.00x) |
| scale | index-nest check | - | ≤ 5x | PASS | no counter reached the floor |
| scale | index-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | index-nest build | 3.96x | ≤ 5x | PASS | hashes 3645 → 14417 (3.96x, limit 5.00x) |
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
| fmt | hd fmt, 10k lines | 24 ms | ≤ 200 ms | PASS |  |
| fmt | second hd fmt changes nothing | no change | idempotent | PASS |  |
| check-cost | checked run time / unchecked run time | 2.65x | ≤ 1.30x | FAIL | median of 7 interleaved paired ratios; checked 331 ms, unchecked 124 ms |
| dev-speed | geomean dev / optimized | - | ≤ 4.00x | FAIL | optimized work is within noise: string-build (48.0 ms) |
| dev-speed | worst case dev / optimized | - | ≤ 10.00x | FAIL | optimized work is within noise: string-build (48.0 ms) |

## Pillar 2

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| resources | warm check, 10k lines: CPU time | 0.0 ms | ≤ 200 ms | PASS |  |
| resources | warm check, 10k lines: peak RSS | 24.0 MB | ≤ 50.0 MB | PASS |  |
| resources | check, small, cold | 0.15 CPU-s, 93.7 MB | completes ≤ 30 s | PASS | wall 103 ms |
| resources | check, small, warm | 0.00 CPU-s, 26.4 MB | completes ≤ 30 s | PASS | wall 6.0 ms |
| resources | test, small, cold | 0.90 CPU-s, 185.8 MB | completes ≤ 30 s | PASS | wall 493 ms |
| resources | test, small, warm | 0.01 CPU-s, 44.9 MB | completes ≤ 30 s | PASS | wall 17 ms |
| resources | build, small, cold | 0.82 CPU-s, 173.6 MB | completes ≤ 30 s | PASS | wall 444 ms |
| resources | build, small, warm | 0.00 CPU-s, 26.5 MB | completes ≤ 30 s | PASS | wall 6.0 ms |
| resources | check, 10k, cold | 0.40 CPU-s, 125.8 MB | completes ≤ 30 s | PASS | wall 224 ms |
| resources | check, 10k, warm | 0.00 CPU-s, 24.0 MB | completes ≤ 30 s | PASS | wall 7.0 ms |
| resources | test, 10k, cold | 1.36 CPU-s, 231.4 MB | completes ≤ 30 s | PASS | wall 784 ms |
| resources | test, 10k, warm | 0.05 CPU-s, 65.7 MB | completes ≤ 30 s | PASS | wall 36 ms |
| resources | build, 10k, cold | 0.82 CPU-s, 175.1 MB | completes ≤ 30 s | PASS | wall 443 ms |
| resources | build, 10k, warm | 0.00 CPU-s, 26.7 MB | completes ≤ 30 s | PASS | wall 7.0 ms |
| resources | check, 50k, cold | 1.04 CPU-s, 278.3 MB | completes ≤ 150 s | PASS | wall 567 ms |
| resources | check, 50k, warm | 0.01 CPU-s, 30.0 MB | completes ≤ 150 s | PASS | wall 11 ms |
| resources | test, 50k, cold | 3.41 CPU-s, 458.6 MB | completes ≤ 150 s | PASS | wall 2102 ms |
| resources | test, 50k, warm | 0.21 CPU-s, 119.4 MB | completes ≤ 150 s | PASS | wall 135 ms |
| resources | build, 50k, cold | 0.83 CPU-s, 183.3 MB | completes ≤ 150 s | PASS | wall 459 ms |
| resources | build, 50k, warm | 0.00 CPU-s, 32.7 MB | completes ≤ 150 s | PASS | wall 11 ms |
| long-session | RSS growth, REPL inputs 100 to 1000 | 35.7 MB | ≤ 22.0 MB | FAIL | RSS 131.9 MB at input 100, 138.4 MB at input 1000; build per input 91 ms at 50, 78 ms at 1000; 4 KiB pages |
| startup | hd --version: wall time | 2.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: peak RSS | 9.6 MB | ≤ 10.0 MB | PASS |  |
| startup | hd check empty.hd, just written: wall time | 4.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: peak RSS | 17.3 MB | ≤ 10.0 MB | FAIL |  |
| startup | hd check empty.hd, settled: wall time | 4.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: peak RSS | 16.8 MB | ≤ 10.0 MB | FAIL |  |
| concurrency | p95 latency at N = 4 vs N = 1 | 1.59x | ≤ 1.50x | FAIL | p95 103 ms at N = 1; 4 cores; total CPU 290 ms |
| concurrency | p95 latency at N = 16 vs N = 1 | 2.98x | ≤ 6.00x | PASS | p95 103 ms at N = 1; 4 cores; total CPU 670 ms |
| concurrency | total CPU growth exponent, N = 1 to 16 | 0.54 | &lt; 1.00 (sublinear) | PASS | 150 ms at N = 1, 670 ms at N = 16 |
| disk | artifacts per worktree | 0.0 MB | ≤ 10.0 MB | PASS | 10 files; HD_CACHE 19.8 MB, shared per user, not counted |
| disk | toolchain, once per machine | 36.6 MB | recorded, no target | PASS | toolchain files: /home/runner/work/hd-lang/hd-lang/target/dist/hd |
| parallel-speedup | speedup, 50k lines, 4 threads vs 1 | 2.28x | ≥ 2.40x | FAIL | by --jobs |
| cache-contention | dependency cache, 8 concurrent fetches: no corruption | intact | no corruption | PASS |  |
| cache-contention | dependency cache, 8 concurrent fetches: fetched once | 16 | ≤ 2, one check's connections | FAIL | connections to the remote |
| cache-contention | compilation cache, 8 concurrent checks: no corruption | intact | no corruption | PASS |  |
| cache-contention | compilation cache, 8 concurrent checks: written once | 36 files | the files of one check's cache | PASS | one check alone: 36 files |
| cache-growth | cache size after 100 edits, cap 5 MB | 4.4 MB | ≤ 5.0 MB | PASS | cap set by HD_CACHE_MAX_SIZE |
| io-per-check | source files read, warm check after one edit | 1 | ≤ 1 | PASS | 80 stat'ed; 79 source files; edited src/m039.hd |
| fetch-dedup | connections to the remote, 4 worktrees | 2 | = the first worktree's | PASS | the first worktree's: 2 |

## Pillar 3

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| proptest-perf | property cases per second | 100k/s | ≥ 100k/s | PASS | 6000 extra cases took 60 ms; hd test, median of 3 |
| proptest-perf | time to shrink a known failure | 5.0 ms | ≤ 1000 ms | PASS | shrink=500 minus shrink=0, median of 3 |
| unit-test-perf | 1,000 unit tests, warm | 47 ms | ≤ 1000 ms | PASS | the run reports 1000 of 1000 passed |
| unit-test-perf | overhead per unit test | 0.0 ms | ≤ 1.0 ms | PASS | 100 tests: 17 ms |
| integration-test-perf | setup per integration test program | 1.0 ms | ≤ 20 ms | PASS | 10 programs: 27 ms for 21 tests, 1.3 ms per test |
| integration-test-perf | total time growth in programs | 0.468 | exponent &lt; 1 (sublinear) | PASS | beyond the 0-program run: 8.0 ms at 2, 17 ms at 10 programs |
| integration-test-perf | cost per doc test | 4.4 ms | ≤ 20 ms | PASS | 10 doc tests: 54 ms; the run reports 11 of 11 passed |
| runtime | geomean hd / Node | 0.25x | ≤ 1.50x | PASS | 5 cases |
| runtime | fib: hd / Node | 0.76x | ≤ 3.00x | PASS | hd 5.9 ms (p10 5.9, p90 5.9), Node 7.7 ms; release build, run as hd FILE.cwasm |
| runtime | sum: hd / Node | 0.06x | ≤ 3.00x | PASS | hd 2.7 ms (p10 2.7, p90 2.7), Node 43 ms; release build, run as hd FILE.cwasm |
| runtime | string-build: hd / Node | 0.16x | ≤ 3.00x | PASS | hd 0.8 ms (p10 0.8, p90 0.8), Node 5.2 ms; release build, run as hd FILE.cwasm |
| runtime | map: hd / Node | 0.56x | ≤ 3.00x | PASS | hd 3.2 ms (p10 3.2, p90 3.2), Node 5.8 ms; release build, run as hd FILE.cwasm |
| runtime | sort: hd / Node | 0.24x | ≤ 3.00x | PASS | hd 4.4 ms (p10 4.4, p90 4.6), Node 19 ms; release build, run as hd FILE.cwasm |
| allocations | counted loop, bytes per iteration | 0.00 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | list loop, bytes per iteration | 0.00 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | map loop, bytes per iteration | 0.02 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | iterator chain, bytes per iteration | 0.00 B/iter | ≤ 1 allocation (≤ 32 B/iter) | PASS | release build, run as hd FILE.wasm |
| size-startup-heap | tiny program, release Wasm size | 5128 B | ≤ 2048 B | FAIL | benchmarks: fib 4807 B, sum 4593 B, string-build 7448 B, map 6723 B, sort 11939 B |
| size-startup-heap | tiny program, start to first output | 2.0 ms | ≤ 5.0 ms | PASS | release build, run as hd FILE.cwasm |
| size-startup-heap | peak heap, map: hd / Node | 0.49x | ≤ 2.00x | PASS | hd +6.8 MB, Node +13.9 MB over an empty program |
| size-startup-heap | peak heap, string-build: hd / Node | 0.13x | ≤ 2.00x | PASS | hd +2.6 MB, Node +19.8 MB over an empty program |
| host-call-overhead | Console println, per call | 2.9 µs | ≤ 1.0 µs | FAIL | 100000 calls; release build, run as hd FILE.cwasm |
| host-call-overhead | Fs read_text!, per call | 9.1 µs | ≤ 10 µs | PASS | 10000 calls; release build, run as hd FILE.cwasm |
| host-call-overhead | serde boundary (list_dir!), per call | 16 µs | ≤ 5.0 µs | FAIL | 10000 calls; release build, run as hd FILE.cwasm |
| suspension-overhead | await of a ready value, per await | 0.00 ns | ≤ 100 ns | PASS | 0.00 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | all! of two ready tasks, throughput | 13.3M/s | ≥ 1.0M/s | PASS | 150 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | race! of two ready tasks, throughput | 9.3M/s | ≥ 1.0M/s | PASS | 215 ns per iteration; release build, run as hd FILE.cwasm |
| serde-throughput | JSON encode, hd / Node MB/s | 0.20x | ≥ 0.50x | FAIL | median of 7 interleaved paired ratios; hd 122 MB/s (45488 B document), Node 610 MB/s; HD work 448 ms over 1260 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| serde-throughput | JSON decode, hd / Node MB/s | 0.20x | ≥ 0.50x | FAIL | median of 7 interleaved paired ratios; hd 47 MB/s (45488 B document), Node 235 MB/s; HD work 475 ms over 510 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | string build, hd / Node MB/s | 6.26x | ≥ 0.50x | PASS | median of 7 interleaved paired ratios; hd 1149 MB/s (1088890 B document), Node 183 MB/s; HD work 506 ms over 560 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | split, hd / Node MB/s | 1.35x | ≥ 0.50x | PASS | median of 7 interleaved paired ratios; hd 559 MB/s (1088890 B document), Node 416 MB/s; HD work 390 ms over 210 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | regex find_all, hd / Node MB/s | 0.45x | ≥ 0.50x | FAIL | median of 7 interleaved paired ratios; hd 59 MB/s (1088890 B document), Node 133 MB/s; HD work 524 ms over 30 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| dead-code | Wasm bytes per 1,000 lines | 5206 B | ≤ 10240 B | PASS | 11537 B at 1075 lines, 58397 B at 10076 lines; release build, run as hd FILE.wasm |
| dead-code | no unused std in the program | none | none | PASS | 894 B either way; checked sizes, and import and export names |
| long-run-memory | RSS growth after warm-up, 1 min | 0.0 MB | ≤ 10.0 MB | PASS | 16608000 requests; RSS 25.5 MB after warm-up, 25.5 MB at the end; release build, run as hd FILE.cwasm |

## Correctness gate

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| conformance | pass rate, known failures excluded | 100.0% | ≥ 100.0% | PASS | 10294 of 10294 unlisted cases passed |
| conformance | listed known failures | 0 | ≤ 0 | PASS | KNOWN_FAILURES.tsv |
| incremental-soundness | incremental equals clean, after each edit | 100.0% | ≥ 100.0% | PASS | 20 of 20 runs matched over 16 edits |

## Recent runs

- [2026-12-10T03](daily/2026-12-10T03.json)
- [2026-12-09T08](daily/2026-12-09T08.json)
- [2026-12-08T23](daily/2026-12-08T23.json)
- [2026-12-08T09](daily/2026-12-08T09.json)
- [2026-12-08T02](daily/2026-12-08T02.json)
- [2026-12-07T05](daily/2026-12-07T05.json)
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
