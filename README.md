# Daily goal metrics

Finished: 2026-12-14T11:51:26.422Z. Commit: 3c09e4fbce8772cd175c43537805c75703a194b1.
Machine: ubuntu-latest, 4 CPUs (AMD EPYC 9V74 80-Core Processor).
Compiler: target/dist/hd.

300 passed, 16 failed, 0 n/a.

Timing movements of 10% or less are flagged as noise, not regressions.

## Changed since the previous run

- edit-latency: p50 check after an edit: pass 39 ms → pass 35 ms
- cold-check: median cold check, 10k lines: pass 260 ms → pass 230 ms
- test-latency: median edit-then-test: pass 168 ms → pass 141 ms
- pathological: overlapping-from: time at 4x: pass 162 ms → pass 137 ms
- pathological: deep-blocks: time at 4x: pass 143 ms → pass 115 ms
- pathological: deep-parens: time at 4x: pass 149 ms → pass 117 ms
- pathological: method-chain: time at 4x: pass 143 ms → pass 115 ms
- pathological: iterator-chain: time at 4x: pass 156 ms → pass 120 ms
- pathological: wide-list-literal: time at 4x: pass 263 ms → pass 197 ms
- pathological: large-enum-match: time at 4x: pass 145 ms → pass 116 ms
- pathological: deep-generic: time at 4x: pass 154 ms → pass 125 ms
- pathological: big-file: time at 4x: pass 266 ms → pass 204 ms
- pathological: big-file: growth exponent: fail 1.33 → pass noise
- fmt: hd fmt, 10k lines: pass 33 ms → pass 26 ms
- long-session: RSS growth, REPL inputs 100 to 1000: pass 4.4 MB → pass 21.1 MB
- startup: hd --version: wall time: pass 4.0 ms → pass 3.0 ms
- startup: hd check empty.hd, just written: wall time: pass 5.0 ms → pass 4.0 ms
- cache-contention: compilation cache, 8 concurrent checks: written once: pass 36 files → fail 36 files
- proptest-perf: property cases per second: fail 70k/s → fail 95k/s
- proptest-perf: time to shrink a known failure: pass 8.0 ms → pass 4.0 ms
- unit-test-perf: 1,000 unit tests, warm: pass 112 ms → pass 83 ms
- integration-test-perf: setup per integration test program: pass 2.2 ms → pass 1.5 ms
- integration-test-perf: total time growth in programs: pass 0.456 → pass 0.526
- integration-test-perf: cost per doc test: pass 8.8 ms → pass 6.8 ms
- runtime: map: hd / Node: pass 1.01x → pass 0.80x
- allocations: counted loop, bytes per iteration: pass 0.02 B/iter → pass 0.00 B/iter
- allocations: list loop, bytes per iteration: pass 0.02 B/iter → pass 0.00 B/iter
- allocations: map loop, bytes per iteration: pass 0.00 B/iter → pass 0.01 B/iter
- size-startup-heap: tiny program, start to first output: pass 3.0 ms → pass 2.0 ms
- host-call-overhead: serde boundary (list_dir!), per call: fail 20 µs → fail 16 µs
- suspension-overhead: await of a ready value, per await: pass 5.0 ns → pass 0.00 ns
- suspension-overhead: all! of two ready tasks, throughput: pass 10.5M/s → pass 12.9M/s
- serde-throughput: JSON decode, hd / Node MB/s: fail 0.11x → fail 0.13x
- conformance: listed known failures: fail 5 → pass 0

## Pillar 1

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| edit-latency | p50 check after an edit | 35 ms | ≤ 50 ms | PASS |  |
| edit-latency | p95 check after an edit | 39 ms | ≤ 200 ms | PASS | Timing change ≤10%: noise. |
| cold-check | median cold check, 10k lines | 230 ms | ≤ 1000 ms | PASS |  |
| test-latency | median edit-then-test | 141 ms | ≤ 300 ms | PASS |  |
| mistakes | programs with exactly one diagnostic | 100.0% | ≥ 95.0% | PASS | 67 of 67 |
| mistakes | one diagnostic with the expected code | 100.0% | ≥ 95.0% | PASS | 67 of 67 |
| mistakes | fix-it makes hd check pass | 53.7% | ≥ 80.0% | FAIL | 36 of 67 resolved; 36 offered a fix-it |
| mistakes | largest diagnostic text (bytes / 4) | 70 tokens | ≤ 60 tokens | FAIL | largest: mut-on-binding-type; median 35 tokens, 140 B; 63 of 67 within |
| mistakes | largest diagnostic JSON (bytes / 4) | 184 tokens | ≤ 60 tokens | FAIL | largest: interpolate-optional, 735 B; median 76 tokens, 303 B; 67 diagnostics |
| answer-size | hd doc of a data type | 153 B | ≤ 1000 B | PASS |  |
| answer-size | one failing hd test, text | 319 B | ≤ 800 B | PASS |  |
| answer-size | one failing test, JSON object | 139 B | ≤ 400 B | PASS |  |
| answer-size | one diagnostic, JSON object | 159 B | ≤ 600 B | PASS |  |
| determinism | inputs with byte-identical output | 8 of 8 | all identical | PASS |  |
| pathological | overlapping-from: time at 4x | 137 ms | ≤ 2000 ms | PASS |  |
| pathological | overlapping-from: peak RSS at 4x | 97.5 MB | ≤ 200.0 MB | PASS |  |
| pathological | overlapping-from: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 121.0 → 137.0 ms, start-up 114.0 ms |
| pathological | deep-blocks: time at 4x | 115 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-blocks: peak RSS at 4x | 87.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-blocks: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 114.0 → 115.0 ms, start-up 114.0 ms |
| pathological | deep-parens: time at 4x | 117 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-parens: peak RSS at 4x | 85.5 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-parens: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 120.0 → 117.0 ms, start-up 114.0 ms |
| pathological | method-chain: time at 4x | 115 ms | ≤ 2000 ms | PASS |  |
| pathological | method-chain: peak RSS at 4x | 91.4 MB | ≤ 200.0 MB | PASS |  |
| pathological | method-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 116.0 → 115.0 ms, start-up 114.0 ms |
| pathological | iterator-chain: time at 4x | 120 ms | ≤ 2000 ms | PASS |  |
| pathological | iterator-chain: peak RSS at 4x | 91.3 MB | ≤ 200.0 MB | PASS |  |
| pathological | iterator-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 121.0 → 120.0 ms, start-up 114.0 ms |
| pathological | wide-list-literal: time at 4x | 197 ms | ≤ 2000 ms | PASS |  |
| pathological | wide-list-literal: peak RSS at 4x | 117.0 MB | ≤ 200.0 MB | PASS |  |
| pathological | wide-list-literal: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 160.0 → 197.0 ms, start-up 114.0 ms |
| pathological | large-enum-match: time at 4x | 116 ms | ≤ 2000 ms | PASS |  |
| pathological | large-enum-match: peak RSS at 4x | 92.8 MB | ≤ 200.0 MB | PASS |  |
| pathological | large-enum-match: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 116.0 → 116.0 ms, start-up 114.0 ms |
| pathological | deep-generic: time at 4x | 125 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-generic: peak RSS at 4x | 87.8 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-generic: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 120.0 → 125.0 ms, start-up 114.0 ms |
| pathological | question-chain: time at 4x | 128 ms | ≤ 2000 ms | PASS | Timing change ≤10%: noise. |
| pathological | question-chain: peak RSS at 4x | 93.8 MB | ≤ 200.0 MB | PASS |  |
| pathological | question-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 128.0 → 128.0 ms, start-up 114.0 ms |
| pathological | big-file: time at 4x | 204 ms | ≤ 2000 ms | PASS |  |
| pathological | big-file: peak RSS at 4x | 135.7 MB | ≤ 200.0 MB | PASS |  |
| pathological | big-file: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 156.0 → 204.0 ms, start-up 114.0 ms |
| scale | fn-items check | 4.10x | ≤ 5x | PASS | hashes 169683 → 696201 (4.10x, limit 5.00x) |
| scale | fn-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 24500 → 98000 (4.00x, limit 5.00x) |
| scale | fn-items build | 4.07x | ≤ 5x | PASS | hashes 539628 → 2194665 (4.07x, limit 5.00x) |
| scale | bang-chain check | 4.10x | ≤ 5x | PASS | hashes 165269 → 678091 (4.10x, limit 5.00x) |
| scale | bang-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 20500 → 82000 (4.00x, limit 5.00x) |
| scale | bang-chain build | 4.07x | ≤ 5x | PASS | hashes 510115 → 2076579 (4.07x, limit 5.00x) |
| scale | struct-items check | 4.09x | ≤ 5x | PASS | hashes 179329 → 733980 (4.09x, limit 5.00x) |
| scale | struct-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 48000 → 192000 (4.00x, limit 5.00x) |
| scale | struct-items build | 4.02x | ≤ 5x | PASS | hashes 721797 → 2904891 (4.02x, limit 5.00x) |
| scale | enum-items check | 4.07x | ≤ 5x | PASS | hashes 461474 → 1878874 (4.07x, limit 5.00x) |
| scale | enum-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 94000 → 376000 (4.00x, limit 5.00x) |
| scale | enum-items build | 4.03x | ≤ 5x | PASS | hashes 1499339 → 6047697 (4.03x, limit 5.00x) |
| scale | trait-items check | 4.03x | ≤ 5x | PASS | hashes 843991 → 3397815 (4.03x, limit 5.00x) |
| scale | trait-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 90000 → 360000 (4.00x, limit 5.00x) |
| scale | trait-items build | 4.04x | ≤ 5x | PASS | hashes 1811393 → 7321543 (4.04x, limit 5.00x) |
| scale | impl-methods check | 4.14x | ≤ 5x | PASS | hashes 252964 → 1047682 (4.14x, limit 5.00x) |
| scale | impl-methods fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 34000 → 136000 (4.00x, limit 5.00x) |
| scale | impl-methods build | 4.07x | ≤ 5x | PASS | hashes 797730 → 3244922 (4.07x, limit 5.00x) |
| scale | traits-of-one-struct check | 4.05x | ≤ 5x | PASS | hashes 605316 → 2454330 (4.05x, limit 5.00x) |
| scale | traits-of-one-struct fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 58500 → 234000 (4.00x, limit 5.00x) |
| scale | traits-of-one-struct build | 4.06x | ≤ 5x | PASS | hashes 1215727 → 4936918 (4.06x, limit 5.00x) |
| scale | impls-of-one-trait check | 4.06x | ≤ 5x | PASS | hashes 532320 → 2163193 (4.06x, limit 5.00x) |
| scale | impls-of-one-trait fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 58500 → 234000 (4.00x, limit 5.00x) |
| scale | impls-of-one-trait build | 4.03x | ≤ 5x | PASS | hashes 1542084 → 6220937 (4.03x, limit 5.00x) |
| scale | operator-impls check | 4.04x | ≤ 5x | PASS | hashes 673689 → 2724594 (4.04x, limit 5.00x) |
| scale | operator-impls fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 92000 → 368000 (4.00x, limit 5.00x) |
| scale | operator-impls build | 4.03x | ≤ 5x | PASS | hashes 1600344 → 6454760 (4.03x, limit 5.00x) |
| scale | derive-items check | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | derive-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 82000 → 328000 (4.00x, limit 5.00x) |
| scale | derive-items build | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | dyn-values check | 4.04x | ≤ 5x | PASS | hashes 774393 → 3130814 (4.04x, limit 5.00x) |
| scale | dyn-values fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 62000 → 248000 (4.00x, limit 5.00x) |
| scale | dyn-values build | 4.01x | ≤ 5x | PASS | hashes 6626216 → 26538439 (4.01x, limit 5.00x) |
| scale | consts check | 4.19x | ≤ 5x | PASS | hashes 44952 → 188563 (4.19x, limit 5.00x) |
| scale | consts fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | consts build | 4.03x | ≤ 5x | PASS | hashes 263882 → 1063202 (4.03x, limit 5.00x) |
| scale | local-items check | 4.06x | ≤ 5x | PASS | hashes 518570 → 2106446 (4.06x, limit 5.00x) |
| scale | local-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 79500 → 318000 (4.00x, limit 5.00x) |
| scale | local-items build | 4.04x | ≤ 5x | PASS | hashes 1436261 → 5798311 (4.04x, limit 5.00x) |
| scale | syntax-items check | 4.01x | ≤ 5x | PASS | held_types 2394 → 9594 (4.01x, limit 5.00x) |
| scale | syntax-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 321000 → 1284000 (4.00x, limit 5.00x) |
| scale | syntax-items build | 4.01x | ≤ 5x | PASS | held_types 2394 → 9594 (4.01x, limit 5.00x) |
| scale | struct-chain check | 4.16x | ≤ 5x | PASS | hashes 123849 → 515369 (4.16x, limit 5.00x) |
| scale | struct-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 21000 → 84000 (4.00x, limit 5.00x) |
| scale | struct-chain-values check | 4.09x | ≤ 5x | PASS | hashes 99857 → 408779 (4.09x, limit 5.00x) |
| scale | struct-chain-values fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | struct-chain-values build | 4.03x | ≤ 5x | PASS | hashes 232181 → 935360 (4.03x, limit 5.00x) |
| scale | modules check | 4.02x | ≤ 5x | PASS | hashes 830040 → 3334141 (4.02x, limit 5.00x) |
| scale | modules fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 36000 → 144000 (4.00x, limit 5.00x) |
| scale | modules build | 4.03x | ≤ 5x | PASS | hashes 1207567 → 4865136 (4.03x, limit 5.00x) |
| scale | use-names check | 4.09x | ≤ 5x | PASS | hashes 178161 → 729258 (4.09x, limit 5.00x) |
| scale | use-names fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 36000 → 144000 (4.00x, limit 5.00x) |
| scale | use-names build | 4.06x | ≤ 5x | PASS | hashes 548713 → 2228576 (4.06x, limit 5.00x) |
| scale | generic-fns check | 4.07x | ≤ 5x | PASS | hashes 256564 → 1044912 (4.07x, limit 5.00x) |
| scale | generic-fns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 41500 → 166000 (4.00x, limit 5.00x) |
| scale | generic-fns build | 4.04x | ≤ 5x | PASS | hashes 933393 → 3768929 (4.04x, limit 5.00x) |
| scale | generic-params check | 4.00x | ≤ 5x | PASS | scope_probes 600 → 2400 (4.00x, limit 5.00x) |
| scale | generic-params fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 1800 → 7200 (4.00x, limit 5.00x) |
| scale | generic-params build | 4.04x | ≤ 5x | PASS | hashes 22079 → 89124 (4.04x, limit 5.00x) |
| scale | param-bounds check | 4.08x | ≤ 5x | PASS | hashes 45396 → 185155 (4.08x, limit 5.00x) |
| scale | param-bounds fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 7100 → 28400 (4.00x, limit 5.00x) |
| scale | param-bounds build | 4.05x | ≤ 5x | PASS | hashes 56891 → 230271 (4.05x, limit 5.00x) |
| scale | type-defaults check | 4.01x | ≤ 5x | PASS | hashes 1022920 → 4101159 (4.01x, limit 5.00x) |
| scale | type-defaults fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 118000 → 472000 (4.00x, limit 5.00x) |
| scale | type-defaults build | 4.03x | ≤ 5x | PASS | hashes 2120073 → 8534859 (4.03x, limit 5.00x) |
| scale | alias-chain check | 4.00x | ≤ 5x | PASS | type_nodes 3399 → 13599 (4.00x, limit 5.00x) |
| scale | alias-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 9200 → 36800 (4.00x, limit 5.00x) |
| scale | alias-chain build | 4.00x | ≤ 5x | PASS | type_nodes 3399 → 13599 (4.00x, limit 5.00x) |
| scale | row-chain check | 4.09x | ≤ 5x | PASS | hashes 197779 → 808439 (4.09x, limit 5.00x) |
| scale | row-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 35000 → 140000 (4.00x, limit 5.00x) |
| scale | row-chain build | 4.06x | ≤ 5x | PASS | hashes 593062 → 2406130 (4.06x, limit 5.00x) |
| scale | row-traits check | 4.00x | ≤ 5x | PASS | scope_probes 2200 → 8800 (4.00x, limit 5.00x) |
| scale | row-traits fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 7400 → 29600 (4.00x, limit 5.00x) |
| scale | row-traits build | 4.00x | ≤ 5x | PASS | scope_probes 2200 → 8800 (4.00x, limit 5.00x) |
| scale | closures check | 4.04x | ≤ 5x | PASS | hashes 164446 → 663562 (4.04x, limit 5.00x) |
| scale | closures fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 28000 → 112000 (4.00x, limit 5.00x) |
| scale | closures build | 4.02x | ≤ 5x | PASS | hashes 880606 → 3536584 (4.02x, limit 5.00x) |
| scale | generic-local-fns check | 4.10x | ≤ 5x | PASS | hashes 205961 → 845148 (4.10x, limit 5.00x) |
| scale | generic-local-fns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 42000 → 168000 (4.00x, limit 5.00x) |
| scale | generic-local-fns build | 4.03x | ≤ 5x | PASS | hashes 1144175 → 4612569 (4.03x, limit 5.00x) |
| scale | let-statements check | 4.10x | ≤ 5x | PASS | hashes 33077 → 135556 (4.10x, limit 5.00x) |
| scale | let-statements fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 20000 → 80000 (4.00x, limit 5.00x) |
| scale | let-statements build | 4.10x | ≤ 5x | PASS | hashes 286965 → 1175233 (4.10x, limit 5.00x) |
| scale | matches check | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | matches fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 47000 → 188000 (4.00x, limit 5.00x) |
| scale | matches build | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | enum-arms check | 4.24x | ≤ 5x | PASS | hashes 54145 → 229798 (4.24x, limit 5.00x) |
| scale | enum-arms fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 22500 → 90000 (4.00x, limit 5.00x) |
| scale | enum-arms build | 4.05x | ≤ 5x | PASS | hashes 222817 → 901924 (4.05x, limit 5.00x) |
| scale | tuple-patterns check | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | tuple-patterns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 27500 → 110000 (4.00x, limit 5.00x) |
| scale | tuple-patterns build | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | range-patterns check | 4.08x | ≤ 5x | PASS | hashes 230638 → 940840 (4.08x, limit 5.00x) |
| scale | range-patterns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 59000 → 236000 (4.00x, limit 5.00x) |
| scale | range-patterns build | 4.04x | ≤ 5x | PASS | hashes 948381 → 3827241 (4.04x, limit 5.00x) |
| scale | wide-struct check | 4.13x | ≤ 5x | PASS | hashes 45330 → 187247 (4.13x, limit 5.00x) |
| scale | wide-struct fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 27000 → 108000 (4.00x, limit 5.00x) |
| scale | wide-struct build | 4.02x | ≤ 5x | PASS | hashes 275309 → 1105791 (4.02x, limit 5.00x) |
| scale | call-args check | 4.00x | ≤ 5x | PASS | type_nodes 400 → 1600 (4.00x, limit 5.00x) |
| scale | call-args fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 400 → 1600 (4.00x, limit 5.00x) |
| scale | call-args build | 4.00x | ≤ 5x | PASS | lexed_bytes 400 → 1600 (4.00x, limit 5.00x) |
| scale | binary-chain check | 4.00x | ≤ 5x | PASS | lexed_bytes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | binary-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | binary-chain build | 4.01x | ≤ 5x | PASS | hashes 38251 → 153384 (4.01x, limit 5.00x) |
| scale | interpolation check | 4.00x | ≤ 5x | PASS | lexed_bytes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | interpolation fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | interpolation build | 4.07x | ≤ 5x | PASS | hashes 904748 → 3679092 (4.07x, limit 5.00x) |
| scale | list-literal check | 4.00x | ≤ 5x | PASS | hashes 68871 → 275502 (4.00x, limit 5.00x) |
| scale | list-literal fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 6000 → 24000 (4.00x, limit 5.00x) |
| scale | list-literal build | 4.00x | ≤ 5x | PASS | hashes 569243 → 2278813 (4.00x, limit 5.00x) |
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
| scale | option-nest check | 4.19x | ≤ 5x | PASS | hashes 1811 → 7592 (4.19x, limit 5.00x) |
| scale | option-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | option-nest build | 4.00x | ≤ 5x | PASS | use_facts 1392 → 5568 (4.00x, limit 5.00x) |
| scale | list-type-nest check | 4.11x | ≤ 5x | PASS | hashes 5984 → 24576 (4.11x, limit 5.00x) |
| scale | list-type-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | list-type-nest build | 4.67x | ≤ 5x | PASS | hashes 436843 → 2040758 (4.67x, limit 5.00x) |
| scale | generic-nest check | 4.30x | ≤ 5x | PASS | hashes 1160 → 4985 (4.30x, limit 5.00x) |
| scale | generic-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-nest build | 4.65x | ≤ 5x | PASS | hashes 6198 → 28790 (4.65x, limit 5.00x) |
| scale | paren-nest check | 3.63x | ≤ 5x | PASS | allocs 387 → 1405 (3.63x, limit 5.00x) |
| scale | paren-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | paren-nest build | 3.78x | ≤ 5x | PASS | hashes 1248 → 4717 (3.78x, limit 5.00x) |
| scale | arith-nest check | 4.00x | ≤ 5x | PASS | hashes 420 → 1678 (4.00x, limit 5.00x) |
| scale | arith-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | arith-nest build | 4.71x | ≤ 5x | PASS | hashes 6471 → 30505 (4.71x, limit 5.00x) |
| scale | bool-nest check | 3.95x | ≤ 5x | PASS | hashes 377 → 1489 (3.95x, limit 5.00x) |
| scale | bool-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | bool-nest build | 4.32x | ≤ 5x | PASS | hashes 3845 → 16623 (4.32x, limit 5.00x) |
| scale | bit-nest check | 4.00x | ≤ 5x | PASS | lexed_bytes 512 → 2048 (4.00x, limit 5.00x) |
| scale | bit-nest fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 512 → 2048 (4.00x, limit 5.00x) |
| scale | bit-nest build | 4.17x | ≤ 5x | PASS | hashes 11588 → 48342 (4.17x, limit 5.00x) |
| scale | tuple-nest check | 4.00x | ≤ 5x | PASS | lexed_bytes 336 → 1344 (4.00x, limit 5.00x) |
| scale | tuple-nest fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 336 → 1344 (4.00x, limit 5.00x) |
| scale | tuple-nest build | 4.00x | ≤ 5x | PASS | lexed_bytes 336 → 1344 (4.00x, limit 5.00x) |
| scale | tuple-nest-string check | 4.00x | ≤ 5x | PASS | lexed_bytes 384 → 1536 (4.00x, limit 5.00x) |
| scale | tuple-nest-string fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 384 → 1536 (4.00x, limit 5.00x) |
| scale | tuple-nest-string build | 4.31x | ≤ 5x | PASS | control 406 → 1750 (4.31x, limit 5.00x) |
| scale | if-expr-nest check | 3.75x | ≤ 5x | PASS | hashes 361 → 1353 (3.75x, limit 5.00x) |
| scale | if-expr-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | if-expr-nest build | 3.87x | ≤ 5x | PASS | use_facts 718 → 2782 (3.87x, limit 5.00x) |
| scale | call-nest check | 3.82x | ≤ 5x | PASS | hashes 528 → 2019 (3.82x, limit 5.00x) |
| scale | call-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | call-nest build | 3.21x | ≤ 5x | PASS | hashes 4082 → 13091 (3.21x, limit 5.00x) |
| scale | index-nest check | 4.03x | ≤ 5x | PASS | hashes 3149 → 12680 (4.03x, limit 5.00x) |
| scale | index-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | index-nest build | 4.00x | ≤ 5x | PASS | use_facts 1216 → 4864 (4.00x, limit 5.00x) |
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
| recheck-precision | modules rechecked, public signature edit | 3 | ≤ 3 | PASS | m004 and its dependents |
| errors-per-run | semantic: 10 mistakes reported once | 10 of 10 | all, once | PASS | 0 reported twice or more; 0 on other lines |
| errors-per-run | mixed: 10 mistakes reported once | 10 of 10 | all, once | PASS | 0 reported twice or more; 0 on other lines |
| diag-location | diagnostics on the mistake's line | 98.5% | ≥ 95.0% | PASS | 66 of 67; misses: operator-line-break@9 |
| fixit-safety | fix-its that add no error | 100.0% | ≥ 100.0% | PASS | 36 of 36 safe |
| fmt | hd fmt, 10k lines | 26 ms | ≤ 200 ms | PASS |  |
| fmt | second hd fmt changes nothing | no change | idempotent | PASS |  |
| check-cost | checked run time / unchecked run time | 2.71x | ≤ 1.30x | FAIL | median of 7 interleaved paired ratios; checked 341 ms, unchecked 126 ms |
| dev-speed | geomean dev / optimized | 1.62x | ≤ 4.00x | PASS | fib 1.00x, sum 0.98x, string-build 3.33x, map 1.95x, sort 1.77x |
| dev-speed | worst case dev / optimized | 3.33x | ≤ 10.00x | PASS | string-build |

## Pillar 2

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| resources | warm check, 10k lines: CPU time | 0.0 ms | ≤ 200 ms | PASS |  |
| resources | warm check, 10k lines: peak RSS | 26.6 MB | ≤ 50.0 MB | PASS |  |
| resources | check, small, cold | 0.22 CPU-s, 92.0 MB | completes ≤ 30 s | PASS | wall 139 ms |
| resources | check, small, warm | 0.00 CPU-s, 24.3 MB | completes ≤ 30 s | PASS | wall 6.0 ms |
| resources | test, small, cold | 1.27 CPU-s, 212.7 MB | completes ≤ 30 s | PASS | wall 722 ms |
| resources | test, small, warm | 0.01 CPU-s, 53.2 MB | completes ≤ 30 s | PASS | wall 23 ms |
| resources | build, small, cold | 1.08 CPU-s, 195.5 MB | completes ≤ 30 s | PASS | wall 615 ms |
| resources | build, small, warm | 0.00 CPU-s, 26.7 MB | completes ≤ 30 s | PASS | wall 6.0 ms |
| resources | check, 10k, cold | 0.40 CPU-s, 127.9 MB | completes ≤ 30 s | PASS | wall 226 ms |
| resources | check, 10k, warm | 0.00 CPU-s, 26.6 MB | completes ≤ 30 s | PASS | wall 6.0 ms |
| resources | test, 10k, cold | 1.93 CPU-s, 270.5 MB | completes ≤ 30 s | PASS | wall 1140 ms |
| resources | test, 10k, warm | 0.07 CPU-s, 65.9 MB | completes ≤ 30 s | PASS | wall 50 ms |
| resources | build, 10k, cold | 1.11 CPU-s, 197.1 MB | completes ≤ 30 s | PASS | wall 625 ms |
| resources | build, 10k, warm | 0.00 CPU-s, 26.6 MB | completes ≤ 30 s | PASS | wall 6.0 ms |
| resources | check, 50k, cold | 1.37 CPU-s, 284.8 MB | completes ≤ 150 s | PASS | wall 734 ms |
| resources | check, 50k, warm | 0.00 CPU-s, 30.5 MB | completes ≤ 150 s | PASS | wall 10 ms |
| resources | test, 50k, cold | 4.88 CPU-s, 544.8 MB | completes ≤ 150 s | PASS | wall 2941 ms |
| resources | test, 50k, warm | 0.26 CPU-s, 121.4 MB | completes ≤ 150 s | PASS | wall 155 ms |
| resources | build, 50k, cold | 1.13 CPU-s, 205.3 MB | completes ≤ 150 s | PASS | wall 637 ms |
| resources | build, 50k, warm | 0.00 CPU-s, 32.7 MB | completes ≤ 150 s | PASS | wall 10 ms |
| long-session | RSS growth, REPL inputs 100 to 1000 | 21.1 MB | ≤ 22.0 MB | PASS | RSS 132.5 MB at input 100, 150.1 MB at input 1000; build per input 175 ms at 50, 163 ms at 1000; 4 KiB pages |
| startup | hd --version: wall time | 3.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: peak RSS | 9.5 MB | ≤ 10.0 MB | PASS |  |
| startup | hd check empty.hd, just written: wall time | 4.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: peak RSS | 17.7 MB | ≤ 10.0 MB | FAIL |  |
| startup | hd check empty.hd, settled: wall time | 4.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: peak RSS | 17.5 MB | ≤ 10.0 MB | FAIL |  |
| concurrency | script | - | completes | FAIL | metric worker ended before replying |
| disk | artifacts per worktree | 0.1 MB | ≤ 10.0 MB | PASS | 10 files; HD_CACHE 22.8 MB, shared per user, not counted |
| disk | toolchain, once per machine | 37.2 MB | recorded, no target | PASS | toolchain files: /home/runner/work/hd-lang/hd-lang/target/dist/hd |
| parallel-speedup | speedup, 50k lines, 4 threads vs 1 | 2.32x | ≥ 2.40x | FAIL | by --jobs |
| cache-contention | dependency cache, 8 concurrent fetches: no corruption | intact | no corruption | PASS |  |
| cache-contention | dependency cache, 8 concurrent fetches: fetched once | 2 | ≤ 2, one check's connections | PASS | connections to the remote |
| cache-contention | compilation cache, 8 concurrent checks: no corruption | intact | no corruption | PASS |  |
| cache-contention | compilation cache, 8 concurrent checks: written once | 36 files | the files of one check's cache | FAIL | one check alone: 34 files |
| cache-growth | cache size after 100 edits, cap 5 MB | 4.5 MB | ≤ 5.0 MB | PASS | cap set by HD_CACHE_MAX_SIZE |
| io-per-check | source files read, warm check after one edit | 1 | ≤ 1 | PASS | 80 stat'ed; 79 source files; edited src/m039.hd |
| fetch-dedup | connections to the remote, 4 worktrees | 2 | = the first worktree's | PASS | the first worktree's: 2 |

## Pillar 3

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| proptest-perf | property cases per second | 95k/s | ≥ 100k/s | FAIL | 6000 extra cases took 63 ms; hd test, median of 3 |
| proptest-perf | time to shrink a known failure | 4.0 ms | ≤ 1000 ms | PASS | shrink=500 minus shrink=0, median of 3 |
| unit-test-perf | 1,000 unit tests, warm | 83 ms | ≤ 1000 ms | PASS | the run reports 1000 of 1000 passed |
| unit-test-perf | overhead per unit test | 0.1 ms | ≤ 1.0 ms | PASS | 100 tests: 26 ms |
| integration-test-perf | setup per integration test program | 1.5 ms | ≤ 20 ms | PASS | 10 programs: 36 ms for 21 tests, 1.7 ms per test |
| integration-test-perf | total time growth in programs | 0.526 | exponent &lt; 1 (sublinear) | PASS | beyond the 0-program run: 9.0 ms at 2, 21 ms at 10 programs |
| integration-test-perf | cost per doc test | 6.8 ms | ≤ 20 ms | PASS | 10 doc tests: 87 ms; the run reports 11 of 11 passed |
| runtime | geomean hd / Node | 0.27x | ≤ 1.50x | PASS | 5 cases |
| runtime | fib: hd / Node | 0.37x | ≤ 3.00x | PASS | hd 2.9 ms (p10 2.9, p90 2.9), Node 7.8 ms; release build, run as hd FILE.cwasm |
| runtime | sum: hd / Node | 0.13x | ≤ 3.00x | PASS | hd 5.4 ms (p10 5.4, p90 5.4), Node 43 ms; release build, run as hd FILE.cwasm |
| runtime | string-build: hd / Node | 0.16x | ≤ 3.00x | PASS | hd 0.8 ms (p10 0.8, p90 0.8), Node 5.3 ms; release build, run as hd FILE.cwasm |
| runtime | map: hd / Node | 0.80x | ≤ 3.00x | PASS | hd 4.9 ms (p10 4.9, p90 5.0), Node 6.2 ms; release build, run as hd FILE.cwasm |
| runtime | sort: hd / Node | 0.23x | ≤ 3.00x | PASS | hd 4.4 ms (p10 4.4, p90 4.5), Node 19 ms; release build, run as hd FILE.cwasm |
| allocations | counted loop, bytes per iteration | 0.00 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | list loop, bytes per iteration | 0.00 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | map loop, bytes per iteration | 0.01 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | iterator chain, bytes per iteration | 0.00 B/iter | ≤ 1 allocation (≤ 32 B/iter) | PASS | release build, run as hd FILE.wasm |
| size-startup-heap | tiny program, release Wasm size | 49060 B | ≤ 2048 B | FAIL | benchmarks: fib 49182 B, sum 48972 B, string-build 50644 B, map 52949 B, sort 55284 B |
| size-startup-heap | tiny program, start to first output | 2.0 ms | ≤ 5.0 ms | PASS | release build, run as hd FILE.cwasm |
| size-startup-heap | peak heap, map: hd / Node | 0.56x | ≤ 2.00x | PASS | hd +7.7 MB, Node +13.9 MB over an empty program |
| size-startup-heap | peak heap, string-build: hd / Node | 0.14x | ≤ 2.00x | PASS | hd +2.7 MB, Node +19.8 MB over an empty program |
| host-call-overhead | Console println, per call | 3.0 µs | ≤ 1.0 µs | FAIL | 100000 calls; release build, run as hd FILE.cwasm Timing change ≤10%: noise. |
| host-call-overhead | Fs read_text!, per call | 8.9 µs | ≤ 10 µs | PASS | 10000 calls; release build, run as hd FILE.cwasm Timing change ≤10%: noise. |
| host-call-overhead | serde boundary (list_dir!), per call | 16 µs | ≤ 5.0 µs | FAIL | 10000 calls; release build, run as hd FILE.cwasm |
| suspension-overhead | await of a ready value, per await | 0.00 ns | ≤ 100 ns | PASS | 0.00 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | all! of two ready tasks, throughput | 12.9M/s | ≥ 1.0M/s | PASS | 155 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | race! of two ready tasks, throughput | 8.2M/s | ≥ 1.0M/s | PASS | 245 ns per iteration; release build, run as hd FILE.cwasm |
| serde-throughput | JSON encode, hd / Node MB/s | 0.18x | ≥ 0.50x | FAIL | median of 7 interleaved paired ratios; hd 112 MB/s (45488 B document), Node 609 MB/s; HD work 488 ms over 1260 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| serde-throughput | JSON decode, hd / Node MB/s | 0.13x | ≥ 0.50x | FAIL | median of 7 interleaved paired ratios; hd 30 MB/s (45488 B document), Node 232 MB/s; HD work 513 ms over 360 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | string build, hd / Node MB/s | 6.66x | ≥ 0.50x | PASS | median of 7 interleaved paired ratios; hd 1177 MB/s (1088890 B document), Node 176 MB/s; HD work 441 ms over 500 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | split, hd / Node MB/s | 1.34x | ≥ 0.50x | PASS | median of 7 interleaved paired ratios; hd 557 MB/s (1088890 B document), Node 414 MB/s; HD work 559 ms over 300 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | regex find_all, hd / Node MB/s | 0.42x | ≥ 0.50x | FAIL | median of 7 interleaved paired ratios; hd 53 MB/s (1088890 B document), Node 130 MB/s; HD work 585 ms over 30 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| dead-code | Wasm bytes per 1,000 lines | 7919 B | ≤ 10240 B | PASS | 57910 B at 1075 lines, 129192 B at 10076 lines; release build, run as hd FILE.wasm |
| dead-code | no unused std in the program | none | none | PASS | 48271 B either way; checked sizes, and import and export names |
| long-run-memory | RSS growth after warm-up, 1 min | 0.0 MB | ≤ 10.0 MB | PASS | 14612000 requests; RSS 25.5 MB after warm-up, 25.5 MB at the end; release build, run as hd FILE.cwasm |

## Correctness gate

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| conformance | pass rate, known failures excluded | 100.0% | ≥ 100.0% | PASS | 10079 of 10079 unlisted cases passed |
| conformance | listed known failures | 0 | ≤ 0 | PASS | KNOWN_FAILURES.tsv |
| incremental-soundness | incremental equals clean, after each edit | 100.0% | ≥ 100.0% | PASS | 20 of 20 runs matched over 16 edits |

## Recent runs

- [2026-12-14T11](daily/2026-12-14T11.json)
- [2026-12-14T04](daily/2026-12-14T04.json)
- [2026-12-13T04](daily/2026-12-13T04.json)
- [2026-12-12T13](daily/2026-12-12T13.json)
- [2026-12-12T05](daily/2026-12-12T05.json)
- [2026-12-11T13](daily/2026-12-11T13.json)
- [2026-12-11T06](daily/2026-12-11T06.json)
- [2026-12-10T12](daily/2026-12-10T12.json)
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
