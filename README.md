# Daily goal metrics

Finished: 2026-12-08T09:24:22.333Z. Commit: 1441eaf77d255f2e7f13737a3ef59b7e70ea8f9b.
Machine: ubuntu-latest, 4 CPUs (AMD EPYC 7763 64-Core Processor).
Compiler: target/dist/hd.

299 passed, 19 failed, 0 n/a.

Timing movements of 10% or less are flagged as noise, not regressions.

## Changed since the previous run

- edit-latency: p50 check after an edit: pass 26 ms → pass 40 ms
- edit-latency: p95 check after an edit: pass 27 ms → pass 43 ms
- cold-check: median cold check, 10k lines: pass 151 ms → pass 252 ms
- test-latency: median edit-then-test: pass 73 ms → pass 119 ms
- pathological: overlapping-from: time at 4x: pass 95 ms → pass 156 ms
- pathological: deep-blocks: time at 4x: pass 91 ms → pass 142 ms
- pathological: deep-parens: time at 4x: pass 87 ms → pass 153 ms
- pathological: method-chain: time at 4x: pass 87 ms → pass 143 ms
- pathological: iterator-chain: time at 4x: pass 84 ms → pass 148 ms
- pathological: wide-list-literal: time at 4x: pass 92 ms → pass 146 ms
- pathological: large-enum-match: time at 4x: pass 93 ms → pass 143 ms
- pathological: deep-generic: time at 4x: pass 86 ms → pass 132 ms
- pathological: question-chain: time at 4x: pass 88 ms → pass 131 ms
- pathological: big-file: time at 4x: pass 144 ms → pass 257 ms
- pathological: big-file: growth exponent: pass noise → fail 1.47
- fmt: hd fmt, 10k lines: pass 20 ms → pass 33 ms
- long-session: RSS growth, REPL inputs 100 to 1000: fail 694.4 MB → fail 37.4 MB
- startup: hd --version: wall time: pass 3.0 ms → pass 5.0 ms
- startup: hd check empty.hd, just written: wall time: pass 4.0 ms → pass 6.0 ms
- startup: hd check empty.hd, settled: wall time: pass 4.0 ms → pass 5.0 ms
- cache-contention: compilation cache, 8 concurrent checks: written once: fail 240 files → pass 36 files
- cache-growth: cache size after 100 edits, cap 5 MB: fail 13.8 MB → pass 4.4 MB
- proptest-perf: property cases per second: pass 158k/s → fail 83k/s
- proptest-perf: time to shrink a known failure: pass 2.0 ms → pass 1.0 ms
- unit-test-perf: 1,000 unit tests, warm: pass 38 ms → pass 71 ms
- unit-test-perf: overhead per unit test: pass 0.0 ms → pass 0.1 ms
- integration-test-perf: setup per integration test program: pass 1.0 ms → pass 1.4 ms
- integration-test-perf: cost per doc test: pass 2.9 ms → pass 5.4 ms
- runtime: map: hd / Node: pass 0.50x → pass 0.63x
- runtime: sort: hd / Node: pass 0.35x → pass 0.25x
- size-startup-heap: tiny program, start to first output: pass 2.0 ms → pass 5.0 ms
- size-startup-heap: peak heap, string-build: hd / Node: pass 0.13x → pass 0.11x
- host-call-overhead: Console println, per call: fail 2.2 µs → fail 3.4 µs
- host-call-overhead: Fs read_text!, per call: pass 7.3 µs → pass 9.5 µs
- host-call-overhead: serde boundary (list_dir!), per call: fail 14 µs → fail 20 µs
- suspension-overhead: await of a ready value, per await: pass 0.00 ns → pass 5.0 ns
- suspension-overhead: all! of two ready tasks, throughput: pass 21.1M/s → pass 11.1M/s
- suspension-overhead: race! of two ready tasks, throughput: pass 13.8M/s → pass 7.4M/s
- serde-throughput: JSON decode, hd / Node MB/s: fail 0.19x → fail 0.21x

## Pillar 1

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| edit-latency | p50 check after an edit | 40 ms | ≤ 50 ms | PASS |  |
| edit-latency | p95 check after an edit | 43 ms | ≤ 200 ms | PASS |  |
| cold-check | median cold check, 10k lines | 252 ms | ≤ 1000 ms | PASS |  |
| test-latency | median edit-then-test | 119 ms | ≤ 300 ms | PASS |  |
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
| pathological | overlapping-from: time at 4x | 156 ms | ≤ 2000 ms | PASS |  |
| pathological | overlapping-from: peak RSS at 4x | 97.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | overlapping-from: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 139.0 → 156.0 ms, start-up 135.0 ms |
| pathological | deep-blocks: time at 4x | 142 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-blocks: peak RSS at 4x | 87.8 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-blocks: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 135.0 → 142.0 ms, start-up 135.0 ms |
| pathological | deep-parens: time at 4x | 153 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-parens: peak RSS at 4x | 87.8 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-parens: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 141.0 → 153.0 ms, start-up 135.0 ms |
| pathological | method-chain: time at 4x | 143 ms | ≤ 2000 ms | PASS |  |
| pathological | method-chain: peak RSS at 4x | 91.7 MB | ≤ 200.0 MB | PASS |  |
| pathological | method-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 175.0 → 143.0 ms, start-up 135.0 ms |
| pathological | iterator-chain: time at 4x | 148 ms | ≤ 2000 ms | PASS |  |
| pathological | iterator-chain: peak RSS at 4x | 89.7 MB | ≤ 200.0 MB | PASS |  |
| pathological | iterator-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 131.0 → 148.0 ms, start-up 135.0 ms |
| pathological | wide-list-literal: time at 4x | 146 ms | ≤ 2000 ms | PASS |  |
| pathological | wide-list-literal: peak RSS at 4x | 96.0 MB | ≤ 200.0 MB | PASS |  |
| pathological | wide-list-literal: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 139.0 → 146.0 ms, start-up 135.0 ms |
| pathological | large-enum-match: time at 4x | 143 ms | ≤ 2000 ms | PASS |  |
| pathological | large-enum-match: peak RSS at 4x | 91.3 MB | ≤ 200.0 MB | PASS |  |
| pathological | large-enum-match: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 138.0 → 143.0 ms, start-up 135.0 ms |
| pathological | deep-generic: time at 4x | 132 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-generic: peak RSS at 4x | 87.7 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-generic: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 133.0 → 132.0 ms, start-up 135.0 ms |
| pathological | question-chain: time at 4x | 131 ms | ≤ 2000 ms | PASS |  |
| pathological | question-chain: peak RSS at 4x | 91.4 MB | ≤ 200.0 MB | PASS |  |
| pathological | question-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 143.0 → 131.0 ms, start-up 135.0 ms |
| pathological | big-file: time at 4x | 257 ms | ≤ 2000 ms | PASS |  |
| pathological | big-file: peak RSS at 4x | 127.6 MB | ≤ 200.0 MB | PASS |  |
| pathological | big-file: growth exponent | 1.47 | ≤ 1.30 | FAIL | 2x→4x; 179.0 → 257.0 ms, start-up 135.0 ms |
| scale | fn-items check | 4.10x | ≤ 5x | PASS | hashes 165814 → 680423 (4.10x, limit 5.00x) |
| scale | fn-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 24500 → 98000 (4.00x, limit 5.00x) |
| scale | fn-items build | 4.04x | ≤ 5x | PASS | hashes 525917 → 2125307 (4.04x, limit 5.00x) |
| scale | bang-chain check | 4.10x | ≤ 5x | PASS | hashes 160392 → 658305 (4.10x, limit 5.00x) |
| scale | bang-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 20500 → 82000 (4.00x, limit 5.00x) |
| scale | bang-chain build | 4.05x | ≤ 5x | PASS | hashes 493026 → 1994830 (4.05x, limit 5.00x) |
| scale | struct-items check | 4.11x | ≤ 5x | PASS | hashes 166225 → 682995 (4.11x, limit 5.00x) |
| scale | struct-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 48000 → 192000 (4.00x, limit 5.00x) |
| scale | struct-items build | 4.02x | ≤ 5x | PASS | hashes 691287 → 2778466 (4.02x, limit 5.00x) |
| scale | enum-items check | 4.08x | ≤ 5x | PASS | hashes 445049 → 1815703 (4.08x, limit 5.00x) |
| scale | enum-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 94000 → 376000 (4.00x, limit 5.00x) |
| scale | enum-items build | 4.02x | ≤ 5x | PASS | hashes 1450879 → 5839334 (4.02x, limit 5.00x) |
| scale | trait-items check | 4.02x | ≤ 5x | PASS | hashes 835833 → 3362776 (4.02x, limit 5.00x) |
| scale | trait-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 90000 → 360000 (4.00x, limit 5.00x) |
| scale | trait-items build | 4.02x | ≤ 5x | PASS | hashes 1803105 → 7246877 (4.02x, limit 5.00x) |
| scale | impl-methods check | 4.15x | ≤ 5x | PASS | hashes 235203 → 976101 (4.15x, limit 5.00x) |
| scale | impl-methods fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 34000 → 136000 (4.00x, limit 5.00x) |
| scale | impl-methods build | 4.06x | ≤ 5x | PASS | hashes 763042 → 3094198 (4.06x, limit 5.00x) |
| scale | traits-of-one-struct check | 4.06x | ≤ 5x | PASS | hashes 599504 → 2434744 (4.06x, limit 5.00x) |
| scale | traits-of-one-struct fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 58500 → 234000 (4.00x, limit 5.00x) |
| scale | traits-of-one-struct build | 4.03x | ≤ 5x | PASS | hashes 1187347 → 4789757 (4.03x, limit 5.00x) |
| scale | impls-of-one-trait check | 4.07x | ≤ 5x | PASS | hashes 528395 → 2150319 (4.07x, limit 5.00x) |
| scale | impls-of-one-trait fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 58500 → 234000 (4.00x, limit 5.00x) |
| scale | impls-of-one-trait build | 4.03x | ≤ 5x | PASS | hashes 1500470 → 6053062 (4.03x, limit 5.00x) |
| scale | operator-impls check | 4.05x | ≤ 5x | PASS | hashes 654121 → 2646352 (4.05x, limit 5.00x) |
| scale | operator-impls fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 92000 → 368000 (4.00x, limit 5.00x) |
| scale | operator-impls build | 4.02x | ≤ 5x | PASS | hashes 1546451 → 6220649 (4.02x, limit 5.00x) |
| scale | derive-items check | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | derive-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 82000 → 328000 (4.00x, limit 5.00x) |
| scale | derive-items build | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | dyn-values check | 4.05x | ≤ 5x | PASS | hashes 715797 → 2898186 (4.05x, limit 5.00x) |
| scale | dyn-values fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 62000 → 248000 (4.00x, limit 5.00x) |
| scale | dyn-values build | 4.02x | ≤ 5x | PASS | hashes 2274071 → 9147222 (4.02x, limit 5.00x) |
| scale | consts check | 4.20x | ≤ 5x | PASS | hashes 44071 → 184975 (4.20x, limit 5.00x) |
| scale | consts fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | consts build | 4.02x | ≤ 5x | PASS | hashes 278867 → 1122073 (4.02x, limit 5.00x) |
| scale | local-items check | 4.07x | ≤ 5x | PASS | hashes 496754 → 2020465 (4.07x, limit 5.00x) |
| scale | local-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 79500 → 318000 (4.00x, limit 5.00x) |
| scale | local-items build | 4.03x | ≤ 5x | PASS | hashes 1383487 → 5569478 (4.03x, limit 5.00x) |
| scale | syntax-items check | 4.00x | ≤ 5x | PASS | item_body_checks 1900 → 7600 (4.00x, limit 5.00x) |
| scale | syntax-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 319800 → 1279200 (4.00x, limit 5.00x) |
| scale | syntax-items build | 4.00x | ≤ 5x | PASS | item_body_checks 1900 → 7600 (4.00x, limit 5.00x) |
| scale | struct-chain check | 4.16x | ≤ 5x | PASS | hashes 123745 → 514941 (4.16x, limit 5.00x) |
| scale | struct-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 21000 → 84000 (4.00x, limit 5.00x) |
| scale | struct-chain-values check | 4.09x | ≤ 5x | PASS | hashes 98041 → 401017 (4.09x, limit 5.00x) |
| scale | struct-chain-values fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | struct-chain-values build | 4.00x | ≤ 5x | PASS | scope_probes 4900 → 19600 (4.00x, limit 5.00x) |
| scale | modules check | 4.02x | ≤ 5x | PASS | hashes 811483 → 3262094 (4.02x, limit 5.00x) |
| scale | modules fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 36000 → 144000 (4.00x, limit 5.00x) |
| scale | modules build | 4.02x | ≤ 5x | PASS | hashes 1179180 → 4740904 (4.02x, limit 5.00x) |
| scale | use-names check | 4.10x | ≤ 5x | PASS | hashes 171175 → 701056 (4.10x, limit 5.00x) |
| scale | use-names fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 36000 → 144000 (4.00x, limit 5.00x) |
| scale | use-names build | 4.04x | ≤ 5x | PASS | hashes 532124 → 2147194 (4.04x, limit 5.00x) |
| scale | generic-fns check | 4.02x | ≤ 5x | PASS | hashes 270045 → 1085876 (4.02x, limit 5.00x) |
| scale | generic-fns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 41500 → 166000 (4.00x, limit 5.00x) |
| scale | generic-fns build | 4.01x | ≤ 5x | PASS | hashes 942128 → 3780646 (4.01x, limit 5.00x) |
| scale | generic-params check | 4.00x | ≤ 5x | PASS | scope_probes 800 → 3200 (4.00x, limit 5.00x) |
| scale | generic-params fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 2500 → 10000 (4.00x, limit 5.00x) |
| scale | generic-params build | 4.00x | ≤ 5x | PASS | scope_probes 800 → 3200 (4.00x, limit 5.00x) |
| scale | param-bounds check | 4.00x | ≤ 5x | PASS | scope_probes 1200 → 4800 (4.00x, limit 5.00x) |
| scale | param-bounds fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 7100 → 28400 (4.00x, limit 5.00x) |
| scale | param-bounds build | 4.00x | ≤ 5x | PASS | scope_probes 1200 → 4800 (4.00x, limit 5.00x) |
| scale | type-defaults check | 4.00x | ≤ 5x | PASS | hashes 1025576 → 4102529 (4.00x, limit 5.00x) |
| scale | type-defaults fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 118000 → 472000 (4.00x, limit 5.00x) |
| scale | type-defaults build | 4.01x | ≤ 5x | PASS | hashes 2125059 → 8526577 (4.01x, limit 5.00x) |
| scale | alias-chain check | 4.00x | ≤ 5x | PASS | hashes 110295 → 441297 (4.00x, limit 5.00x) |
| scale | alias-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 9200 → 36800 (4.00x, limit 5.00x) |
| scale | alias-chain build | 4.00x | ≤ 5x | PASS | scope_probes 6000 → 24000 (4.00x, limit 5.00x) |
| scale | row-chain check | 4.09x | ≤ 5x | PASS | hashes 191454 → 783755 (4.09x, limit 5.00x) |
| scale | row-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 35000 → 140000 (4.00x, limit 5.00x) |
| scale | row-chain build | 4.04x | ≤ 5x | PASS | hashes 581446 → 2348055 (4.04x, limit 5.00x) |
| scale | row-traits check | 4.00x | ≤ 5x | PASS | scope_probes 2200 → 8800 (4.00x, limit 5.00x) |
| scale | row-traits fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 7400 → 29600 (4.00x, limit 5.00x) |
| scale | row-traits build | 4.00x | ≤ 5x | PASS | scope_probes 2200 → 8800 (4.00x, limit 5.00x) |
| scale | closures check | 4.01x | ≤ 5x | PASS | hashes 157512 → 631943 (4.01x, limit 5.00x) |
| scale | closures fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 28000 → 112000 (4.00x, limit 5.00x) |
| scale | closures build | 4.00x | ≤ 5x | PASS | hashes 899414 → 3598791 (4.00x, limit 5.00x) |
| scale | generic-local-fns check | 4.10x | ≤ 5x | PASS | hashes 213902 → 876112 (4.10x, limit 5.00x) |
| scale | generic-local-fns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 42000 → 168000 (4.00x, limit 5.00x) |
| scale | generic-local-fns build | 4.02x | ≤ 5x | PASS | hashes 1118025 → 4497309 (4.02x, limit 5.00x) |
| scale | let-statements check | 4.09x | ≤ 5x | PASS | hashes 33079 → 135451 (4.09x, limit 5.00x) |
| scale | let-statements fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 20000 → 80000 (4.00x, limit 5.00x) |
| scale | let-statements build | 4.10x | ≤ 5x | PASS | hashes 280637 → 1150762 (4.10x, limit 5.00x) |
| scale | matches check | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | matches fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 47000 → 188000 (4.00x, limit 5.00x) |
| scale | matches build | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | enum-arms check | 4.28x | ≤ 5x | PASS | hashes 50829 → 217375 (4.28x, limit 5.00x) |
| scale | enum-arms fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 22500 → 90000 (4.00x, limit 5.00x) |
| scale | enum-arms build | 4.05x | ≤ 5x | PASS | hashes 217381 → 881164 (4.05x, limit 5.00x) |
| scale | tuple-patterns check | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | tuple-patterns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 27500 → 110000 (4.00x, limit 5.00x) |
| scale | tuple-patterns build | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | range-patterns check | 4.09x | ≤ 5x | PASS | hashes 224708 → 918491 (4.09x, limit 5.00x) |
| scale | range-patterns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 59000 → 236000 (4.00x, limit 5.00x) |
| scale | range-patterns build | 4.03x | ≤ 5x | PASS | hashes 911075 → 3667430 (4.03x, limit 5.00x) |
| scale | wide-struct check | 4.14x | ≤ 5x | PASS | hashes 39560 → 163841 (4.14x, limit 5.00x) |
| scale | wide-struct fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 27000 → 108000 (4.00x, limit 5.00x) |
| scale | wide-struct build | 4.01x | ≤ 5x | PASS | hashes 260222 → 1044301 (4.01x, limit 5.00x) |
| scale | call-args check | 4.15x | ≤ 5x | PASS | hashes 4156 → 17238 (4.15x, limit 5.00x) |
| scale | call-args fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 2400 → 9600 (4.00x, limit 5.00x) |
| scale | call-args build | 4.05x | ≤ 5x | PASS | hashes 23051 → 93371 (4.05x, limit 5.00x) |
| scale | binary-chain check | 4.00x | ≤ 5x | PASS | lexed_bytes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | binary-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | binary-chain build | 4.03x | ≤ 5x | PASS | hashes 35980 → 145166 (4.03x, limit 5.00x) |
| scale | interpolation check | 4.00x | ≤ 5x | PASS | lexed_bytes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | interpolation fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | interpolation build | 4.03x | ≤ 5x | PASS | hashes 4435813 → 17895763 (4.03x, limit 5.00x) |
| scale | list-literal check | 4.00x | ≤ 5x | PASS | join_work 500 → 2000 (4.00x, limit 5.00x) |
| scale | list-literal fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 6000 → 24000 (4.00x, limit 5.00x) |
| scale | list-literal build | 4.11x | ≤ 5x | PASS | hashes 59011 → 242646 (4.11x, limit 5.00x) |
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
| scale | option-nest build | 4.11x | ≤ 5x | PASS | hashes 12689 → 52129 (4.11x, limit 5.00x) |
| scale | list-type-nest check | 4.40x | ≤ 5x | PASS | hashes 1182 → 5202 (4.40x, limit 5.00x) |
| scale | list-type-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | list-type-nest build | 4.03x | ≤ 5x | PASS | hashes 5890 → 23714 (4.03x, limit 5.00x) |
| scale | generic-nest check | 4.31x | ≤ 5x | PASS | hashes 1589 → 6841 (4.31x, limit 5.00x) |
| scale | generic-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-nest build | 4.55x | ≤ 5x | PASS | hashes 6630 → 30156 (4.55x, limit 5.00x) |
| scale | paren-nest check | 3.58x | ≤ 5x | PASS | allocs 339 → 1214 (3.58x, limit 5.00x) |
| scale | paren-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | paren-nest build | 3.76x | ≤ 5x | PASS | allocs 892 → 3356 (3.76x, limit 5.00x) |
| scale | arith-nest check | 4.01x | ≤ 5x | PASS | hashes 419 → 1679 (4.01x, limit 5.00x) |
| scale | arith-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | arith-nest build | 4.17x | ≤ 5x | PASS | hashes 7477 → 31212 (4.17x, limit 5.00x) |
| scale | bool-nest check | 3.95x | ≤ 5x | PASS | hashes 377 → 1490 (3.95x, limit 5.00x) |
| scale | bool-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | bool-nest build | 4.08x | ≤ 5x | PASS | use_facts 997 → 4069 (4.08x, limit 5.00x) |
| scale | bit-nest check | 4.00x | ≤ 5x | PASS | lexed_bytes 512 → 2048 (4.00x, limit 5.00x) |
| scale | bit-nest fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 512 → 2048 (4.00x, limit 5.00x) |
| scale | bit-nest build | 4.25x | ≤ 5x | PASS | hashes 10888 → 46241 (4.25x, limit 5.00x) |
| scale | tuple-nest check | 4.07x | ≤ 5x | PASS | hashes 1910 → 7778 (4.07x, limit 5.00x) |
| scale | tuple-nest fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 336 → 1344 (4.00x, limit 5.00x) |
| scale | tuple-nest build | 4.01x | ≤ 5x | PASS | hashes 12727 → 51050 (4.01x, limit 5.00x) |
| scale | tuple-nest-string check | 4.04x | ≤ 5x | PASS | hashes 1931 → 7801 (4.04x, limit 5.00x) |
| scale | tuple-nest-string fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 384 → 1536 (4.00x, limit 5.00x) |
| scale | tuple-nest-string build | 4.31x | ≤ 5x | PASS | control 406 → 1750 (4.31x, limit 5.00x) |
| scale | if-expr-nest check | 3.73x | ≤ 5x | PASS | hashes 319 → 1191 (3.73x, limit 5.00x) |
| scale | if-expr-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | if-expr-nest build | 3.84x | ≤ 5x | PASS | use_facts 728 → 2792 (3.84x, limit 5.00x) |
| scale | call-nest check | 3.81x | ≤ 5x | PASS | hashes 530 → 2020 (3.81x, limit 5.00x) |
| scale | call-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | call-nest build | 2.97x | ≤ 5x | PASS | use_facts 365 → 1085 (2.97x, limit 5.00x) |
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
| fmt | hd fmt, 10k lines | 33 ms | ≤ 200 ms | PASS |  |
| fmt | second hd fmt changes nothing | no change | idempotent | PASS |  |
| check-cost | checked run time / unchecked run time | 2.51x | ≤ 1.30x | FAIL | median of 7 interleaved paired ratios; checked 353 ms, unchecked 140 ms |
| dev-speed | geomean dev / optimized | 1.72x | ≤ 4.00x | PASS | fib 1.03x, sum 1.48x, string-build 2.04x, map 1.30x, sort 3.69x |
| dev-speed | worst case dev / optimized | 3.69x | ≤ 10.00x | PASS | sort |

## Pillar 2

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| resources | warm check, 10k lines: CPU time | 0.0 ms | ≤ 200 ms | PASS |  |
| resources | warm check, 10k lines: peak RSS | 26.4 MB | ≤ 50.0 MB | PASS |  |
| resources | check, small, cold | 0.19 CPU-s, 91.6 MB | completes ≤ 30 s | PASS | wall 120 ms |
| resources | check, small, warm | 0.00 CPU-s, 26.3 MB | completes ≤ 30 s | PASS | wall 8.0 ms |
| resources | test, small, cold | 1.25 CPU-s, 180.8 MB | completes ≤ 30 s | PASS | wall 679 ms |
| resources | test, small, warm | 0.02 CPU-s, 44.1 MB | completes ≤ 30 s | PASS | wall 20 ms |
| resources | build, small, cold | 1.12 CPU-s, 169.0 MB | completes ≤ 30 s | PASS | wall 608 ms |
| resources | build, small, warm | 0.00 CPU-s, 26.4 MB | completes ≤ 30 s | PASS | wall 8.0 ms |
| resources | check, 10k, cold | 0.43 CPU-s, 128.0 MB | completes ≤ 30 s | PASS | wall 245 ms |
| resources | check, 10k, warm | 0.00 CPU-s, 26.4 MB | completes ≤ 30 s | PASS | wall 10 ms |
| resources | test, 10k, cold | 1.97 CPU-s, 232.0 MB | completes ≤ 30 s | PASS | wall 1128 ms |
| resources | test, 10k, warm | 0.08 CPU-s, 65.0 MB | completes ≤ 30 s | PASS | wall 54 ms |
| resources | build, 10k, cold | 1.20 CPU-s, 172.8 MB | completes ≤ 30 s | PASS | wall 649 ms |
| resources | build, 10k, warm | 0.00 CPU-s, 26.7 MB | completes ≤ 30 s | PASS | wall 10 ms |
| resources | check, 50k, cold | 1.66 CPU-s, 278.6 MB | completes ≤ 150 s | PASS | wall 879 ms |
| resources | check, 50k, warm | 0.00 CPU-s, 32.5 MB | completes ≤ 150 s | PASS | wall 15 ms |
| resources | test, 50k, cold | 4.77 CPU-s, 455.5 MB | completes ≤ 150 s | PASS | wall 2908 ms |
| resources | test, 50k, warm | 0.29 CPU-s, 117.7 MB | completes ≤ 150 s | PASS | wall 173 ms |
| resources | build, 50k, cold | 1.17 CPU-s, 179.3 MB | completes ≤ 150 s | PASS | wall 641 ms |
| resources | build, 50k, warm | 0.01 CPU-s, 32.7 MB | completes ≤ 150 s | PASS | wall 15 ms |
| long-session | RSS growth, REPL inputs 100 to 1000 | 37.4 MB | ≤ 22.0 MB | FAIL | RSS 126.8 MB at input 100, 164.2 MB at input 1000; build per input 130 ms at 50, 109 ms at 1000; 4 KiB pages |
| startup | hd --version: wall time | 5.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: peak RSS | 9.7 MB | ≤ 10.0 MB | PASS |  |
| startup | hd check empty.hd, just written: wall time | 6.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: peak RSS | 17.3 MB | ≤ 10.0 MB | FAIL |  |
| startup | hd check empty.hd, settled: wall time | 5.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: peak RSS | 16.9 MB | ≤ 10.0 MB | FAIL |  |
| concurrency | p95 latency at N = 4 vs N = 1 | 1.72x | ≤ 1.50x | FAIL | p95 135 ms at N = 1; 4 cores; total CPU 370 ms |
| concurrency | p95 latency at N = 16 vs N = 1 | 2.79x | ≤ 6.00x | PASS | p95 135 ms at N = 1; 4 cores; total CPU 860 ms |
| concurrency | total CPU growth exponent, N = 1 to 16 | 0.53 | &lt; 1.00 (sublinear) | PASS | 200 ms at N = 1, 860 ms at N = 16 |
| disk | artifacts per worktree | 0.0 MB | ≤ 10.0 MB | PASS | 10 files; HD_CACHE 19.8 MB, shared per user, not counted |
| disk | toolchain, once per machine | 35.8 MB | recorded, no target | PASS | toolchain files: /home/runner/work/hd-lang/hd-lang/target/dist/hd |
| parallel-speedup | speedup, 50k lines, 4 threads vs 1 | 2.25x | ≥ 2.40x | FAIL | by --jobs |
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
| proptest-perf | property cases per second | 83k/s | ≥ 100k/s | FAIL | 6000 extra cases took 72 ms; hd test, median of 3 |
| proptest-perf | time to shrink a known failure | 1.0 ms | ≤ 1000 ms | PASS | shrink=500 minus shrink=0, median of 3 |
| unit-test-perf | 1,000 unit tests, warm | 71 ms | ≤ 1000 ms | PASS | the run reports 1000 of 1000 passed |
| unit-test-perf | overhead per unit test | 0.1 ms | ≤ 1.0 ms | PASS | 100 tests: 23 ms |
| integration-test-perf | setup per integration test program | 1.4 ms | ≤ 20 ms | PASS | 10 programs: 39 ms for 21 tests, 1.9 ms per test |
| integration-test-perf | total time growth in programs | 0.617 | exponent &lt; 1 (sublinear) | PASS | beyond the 0-program run: 10 ms at 2, 27 ms at 10 programs |
| integration-test-perf | cost per doc test | 5.4 ms | ≤ 20 ms | PASS | 10 doc tests: 68 ms; the run reports 11 of 11 passed |
| runtime | geomean hd / Node | 0.31x | ≤ 1.50x | PASS | 5 cases |
| runtime | fib: hd / Node | 0.70x | ≤ 3.00x | PASS | hd 6.5 ms (p10 6.5, p90 6.6), Node 9.3 ms, Python 99 ms; release build, run as hd FILE.cwasm |
| runtime | sum: hd / Node | 0.06x | ≤ 3.00x | PASS | hd 3.1 ms (p10 3.1, p90 3.1), Node 53 ms, Python 278 ms; release build, run as hd FILE.cwasm |
| runtime | string-build: hd / Node | 0.42x | ≤ 3.00x | PASS | hd 2.9 ms (p10 2.9, p90 3.0), Node 6.8 ms, Python 16 ms; release build, run as hd FILE.cwasm |
| runtime | map: hd / Node | 0.63x | ≤ 3.00x | PASS | hd 4.8 ms (p10 4.5, p90 5.2), Node 7.6 ms, Python 15 ms; release build, run as hd FILE.cwasm |
| runtime | sort: hd / Node | 0.25x | ≤ 3.00x | PASS | hd 6.1 ms (p10 6.1, p90 6.3), Node 25 ms, Python 19 ms; release build, run as hd FILE.cwasm |
| allocations | counted loop, bytes per iteration | 0.00 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | list loop, bytes per iteration | 0.00 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | map loop, bytes per iteration | 0.00 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | iterator chain, bytes per iteration | 0.00 B/iter | ≤ 1 allocation (≤ 32 B/iter) | PASS | release build, run as hd FILE.wasm |
| size-startup-heap | tiny program, release Wasm size | 5153 B | ≤ 2048 B | FAIL | benchmarks: fib 4852 B, sum 4625 B, string-build 7988 B, map 6721 B, sort 13310 B |
| size-startup-heap | tiny program, start to first output | 5.0 ms | ≤ 5.0 ms | PASS | release build, run as hd FILE.cwasm |
| size-startup-heap | peak heap, map: hd / Node | 0.47x | ≤ 2.00x | PASS | hd +6.5 MB, Node +14.0 MB over an empty program |
| size-startup-heap | peak heap, string-build: hd / Node | 0.11x | ≤ 2.00x | PASS | hd +2.2 MB, Node +19.9 MB over an empty program |
| host-call-overhead | Console println, per call | 3.4 µs | ≤ 1.0 µs | FAIL | 100000 calls; release build, run as hd FILE.cwasm |
| host-call-overhead | Fs read_text!, per call | 9.5 µs | ≤ 10 µs | PASS | 10000 calls; release build, run as hd FILE.cwasm |
| host-call-overhead | serde boundary (list_dir!), per call | 20 µs | ≤ 5.0 µs | FAIL | 10000 calls; release build, run as hd FILE.cwasm |
| suspension-overhead | await of a ready value, per await | 5.0 ns | ≤ 100 ns | PASS | 5.0 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | all! of two ready tasks, throughput | 11.1M/s | ≥ 1.0M/s | PASS | 180 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | race! of two ready tasks, throughput | 7.4M/s | ≥ 1.0M/s | PASS | 270 ns per iteration; release build, run as hd FILE.cwasm |
| serde-throughput | JSON encode, hd / Node MB/s | 0.23x | ≥ 0.50x | FAIL | median of 7 interleaved paired ratios; hd 99 MB/s (45488 B document), Node 436 MB/s; HD work 396 ms over 900 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| serde-throughput | JSON decode, hd / Node MB/s | 0.21x | ≥ 0.50x | FAIL | median of 7 interleaved paired ratios; hd 36 MB/s (45488 B document), Node 170 MB/s; HD work 470 ms over 390 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | string build, hd / Node MB/s | 2.52x | ≥ 0.50x | PASS | median of 7 interleaved paired ratios; hd 361 MB/s (1088890 B document), Node 144 MB/s; HD work 489 ms over 170 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | split, hd / Node MB/s | 1.46x | ≥ 0.50x | PASS | median of 7 interleaved paired ratios; hd 471 MB/s (1088890 B document), Node 323 MB/s; HD work 331 ms over 150 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | regex find_all, hd / Node MB/s | 0.49x | ≥ 0.50x | FAIL | median of 7 interleaved paired ratios; hd 49 MB/s (1088890 B document), Node 100 MB/s; HD work 535 ms over 25 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| dead-code | Wasm bytes per 1,000 lines | 5405 B | ≤ 10240 B | PASS | 11788 B at 1075 lines, 60442 B at 10076 lines; release build, run as hd FILE.wasm |
| dead-code | no unused std in the program | none | none | PASS | 894 B either way; checked sizes, and import and export names |
| long-run-memory | RSS growth after warm-up, 1 min | 0.0 MB | ≤ 10.0 MB | PASS | 13266000 requests; RSS 25.8 MB after warm-up, 25.8 MB at the end; release build, run as hd FILE.cwasm |

## Correctness gate

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| conformance | pass rate, known failures excluded | 100.0% | ≥ 100.0% | PASS | 10277 of 10277 unlisted cases passed |
| conformance | listed known failures | 0 | ≤ 0 | PASS | KNOWN_FAILURES.tsv |
| incremental-soundness | incremental equals clean, after each edit | 100.0% | ≥ 100.0% | PASS | 20 of 20 runs matched over 16 edits |

## Recent runs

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
- [2026-11-25T21](daily/2026-11-25T21.json)
- [2026-11-25T06](daily/2026-11-25T06.json)
- [2026-11-24T22](daily/2026-11-24T22.json)
