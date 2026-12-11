# Daily goal metrics

Finished: 2026-12-11T13:06:55.222Z. Commit: c1521b24564bbbf5b0ba90be040c1911007ccea6.
Machine: ubuntu-latest, 4 CPUs (AMD EPYC 7763 64-Core Processor).
Compiler: target/dist/hd.

302 passed, 16 failed, 0 n/a.

Timing movements of 10% or less are flagged as noise, not regressions.

## Changed since the previous run

- edit-latency: p50 check after an edit: pass 28 ms → pass 42 ms
- edit-latency: p95 check after an edit: pass 31 ms → pass 47 ms
- cold-check: median cold check, 10k lines: pass 183 ms → pass 234 ms
- test-latency: median edit-then-test: pass 93 ms → pass 122 ms
- pathological: overlapping-from: time at 4x: pass 116 ms → pass 154 ms
- pathological: deep-blocks: time at 4x: pass 110 ms → pass 148 ms
- pathological: deep-parens: time at 4x: pass 111 ms → pass 139 ms
- pathological: method-chain: time at 4x: pass 111 ms → pass 143 ms
- pathological: iterator-chain: time at 4x: pass 107 ms → pass 141 ms
- pathological: wide-list-literal: time at 4x: pass 117 ms → pass 153 ms
- pathological: large-enum-match: time at 4x: pass 120 ms → pass 137 ms
- pathological: deep-generic: time at 4x: pass 117 ms → pass 150 ms
- pathological: question-chain: time at 4x: pass 118 ms → pass 143 ms
- pathological: big-file: time at 4x: pass 179 ms → pass 238 ms
- fmt: hd fmt, 10k lines: pass 26 ms → pass 40 ms
- long-session: RSS growth, REPL inputs 100 to 1000: pass 6.9 MB → fail 33.4 MB
- startup: hd --version: wall time: pass 3.0 ms → pass 5.0 ms
- startup: hd check empty.hd, just written: wall time: pass 4.0 ms → pass 6.0 ms
- startup: hd check empty.hd, settled: wall time: pass 5.0 ms → pass 6.0 ms
- concurrency: p95 latency at N = 4 vs N = 1: fail 1.61x → fail 1.80x
- proptest-perf: property cases per second: pass 105k/s → fail 80k/s
- proptest-perf: time to shrink a known failure: pass 3.0 ms → pass 7.0 ms
- unit-test-perf: 1,000 unit tests, warm: pass 44 ms → pass 66 ms
- integration-test-perf: setup per integration test program: pass 1.1 ms → pass 1.5 ms
- integration-test-perf: total time growth in programs: pass 0.551 → pass 0.609
- integration-test-perf: cost per doc test: pass 4.1 ms → pass 5.6 ms
- runtime: geomean hd / Node: pass 0.25x → pass 0.21x
- runtime: fib: hd / Node: pass 0.75x → pass 0.35x
- runtime: map: hd / Node: pass 0.55x → pass 0.62x
- runtime: sort: hd / Node: pass 0.25x → pass 0.19x
- host-call-overhead: serde boundary (list_dir!), per call: fail 16 µs → fail 19 µs
- suspension-overhead: all! of two ready tasks, throughput: pass 13.8M/s → pass 11.4M/s
- suspension-overhead: race! of two ready tasks, throughput: pass 9.5M/s → pass 7.7M/s
- serde-throughput: JSON encode, hd / Node MB/s: fail 0.21x → fail 0.24x
- text-throughput: split, hd / Node MB/s: pass 1.36x → pass 1.51x

## Pillar 1

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| edit-latency | p50 check after an edit | 42 ms | ≤ 50 ms | PASS |  |
| edit-latency | p95 check after an edit | 47 ms | ≤ 200 ms | PASS |  |
| cold-check | median cold check, 10k lines | 234 ms | ≤ 1000 ms | PASS |  |
| test-latency | median edit-then-test | 122 ms | ≤ 300 ms | PASS |  |
| mistakes | programs with exactly one diagnostic | 100.0% | ≥ 95.0% | PASS | 68 of 68 |
| mistakes | one diagnostic with the expected code | 100.0% | ≥ 95.0% | PASS | 68 of 68 |
| mistakes | fix-it makes hd check pass | 54.4% | ≥ 80.0% | FAIL | 37 of 68 resolved; 37 offered a fix-it |
| mistakes | largest diagnostic text (bytes / 4) | 70 tokens | ≤ 60 tokens | FAIL | largest: mut-on-binding-type; median 35 tokens, 139 B; 64 of 68 within |
| mistakes | largest diagnostic JSON (bytes / 4) | 184 tokens | ≤ 60 tokens | FAIL | largest: interpolate-optional, 735 B; median 76 tokens, 303 B; 68 diagnostics |
| answer-size | hd doc of a data type | 153 B | ≤ 1000 B | PASS |  |
| answer-size | one failing hd test, text | 319 B | ≤ 800 B | PASS |  |
| answer-size | one failing test, JSON object | 139 B | ≤ 400 B | PASS |  |
| answer-size | one diagnostic, JSON object | 159 B | ≤ 600 B | PASS |  |
| determinism | inputs with byte-identical output | 8 of 8 | all identical | PASS |  |
| pathological | overlapping-from: time at 4x | 154 ms | ≤ 2000 ms | PASS |  |
| pathological | overlapping-from: peak RSS at 4x | 97.3 MB | ≤ 200.0 MB | PASS |  |
| pathological | overlapping-from: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 143.0 → 154.0 ms, start-up 136.0 ms |
| pathological | deep-blocks: time at 4x | 148 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-blocks: peak RSS at 4x | 87.0 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-blocks: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 142.0 → 148.0 ms, start-up 136.0 ms |
| pathological | deep-parens: time at 4x | 139 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-parens: peak RSS at 4x | 87.8 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-parens: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 147.0 → 139.0 ms, start-up 136.0 ms |
| pathological | method-chain: time at 4x | 143 ms | ≤ 2000 ms | PASS |  |
| pathological | method-chain: peak RSS at 4x | 89.6 MB | ≤ 200.0 MB | PASS |  |
| pathological | method-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 143.0 → 143.0 ms, start-up 136.0 ms |
| pathological | iterator-chain: time at 4x | 141 ms | ≤ 2000 ms | PASS |  |
| pathological | iterator-chain: peak RSS at 4x | 91.2 MB | ≤ 200.0 MB | PASS |  |
| pathological | iterator-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 136.0 → 141.0 ms, start-up 136.0 ms |
| pathological | wide-list-literal: time at 4x | 153 ms | ≤ 2000 ms | PASS |  |
| pathological | wide-list-literal: peak RSS at 4x | 95.4 MB | ≤ 200.0 MB | PASS |  |
| pathological | wide-list-literal: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 145.0 → 153.0 ms, start-up 136.0 ms |
| pathological | large-enum-match: time at 4x | 137 ms | ≤ 2000 ms | PASS |  |
| pathological | large-enum-match: peak RSS at 4x | 93.2 MB | ≤ 200.0 MB | PASS |  |
| pathological | large-enum-match: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 138.0 → 137.0 ms, start-up 136.0 ms |
| pathological | deep-generic: time at 4x | 150 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-generic: peak RSS at 4x | 87.8 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-generic: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 143.0 → 150.0 ms, start-up 136.0 ms |
| pathological | question-chain: time at 4x | 143 ms | ≤ 2000 ms | PASS |  |
| pathological | question-chain: peak RSS at 4x | 92.6 MB | ≤ 200.0 MB | PASS |  |
| pathological | question-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 161.0 → 143.0 ms, start-up 136.0 ms |
| pathological | big-file: time at 4x | 238 ms | ≤ 2000 ms | PASS |  |
| pathological | big-file: peak RSS at 4x | 125.5 MB | ≤ 200.0 MB | PASS |  |
| pathological | big-file: growth exponent | 0.94 | ≤ 1.30 | PASS | 2x→4x; 189.0 → 238.0 ms, start-up 136.0 ms |
| scale | fn-items check | 4.10x | ≤ 5x | PASS | hashes 166306 → 682640 (4.10x, limit 5.00x) |
| scale | fn-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 24500 → 98000 (4.00x, limit 5.00x) |
| scale | fn-items build | 4.05x | ≤ 5x | PASS | hashes 529031 → 2140418 (4.05x, limit 5.00x) |
| scale | bang-chain check | 4.11x | ≤ 5x | PASS | hashes 160892 → 660530 (4.11x, limit 5.00x) |
| scale | bang-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 20500 → 82000 (4.00x, limit 5.00x) |
| scale | bang-chain build | 4.05x | ≤ 5x | PASS | hashes 493924 → 2000252 (4.05x, limit 5.00x) |
| scale | struct-items check | 4.11x | ≤ 5x | PASS | hashes 166217 → 682994 (4.11x, limit 5.00x) |
| scale | struct-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 48000 → 192000 (4.00x, limit 5.00x) |
| scale | struct-items build | 4.02x | ≤ 5x | PASS | hashes 704787 → 2832237 (4.02x, limit 5.00x) |
| scale | enum-items check | 4.08x | ≤ 5x | PASS | hashes 445875 → 1817808 (4.08x, limit 5.00x) |
| scale | enum-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 94000 → 376000 (4.00x, limit 5.00x) |
| scale | enum-items build | 4.02x | ≤ 5x | PASS | hashes 1459663 → 5874629 (4.02x, limit 5.00x) |
| scale | trait-items check | 4.02x | ≤ 5x | PASS | hashes 846895 → 3407648 (4.02x, limit 5.00x) |
| scale | trait-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 90000 → 360000 (4.00x, limit 5.00x) |
| scale | trait-items build | 4.04x | ≤ 5x | PASS | hashes 1793372 → 7240912 (4.04x, limit 5.00x) |
| scale | impl-methods check | 4.15x | ≤ 5x | PASS | hashes 235804 → 978409 (4.15x, limit 5.00x) |
| scale | impl-methods fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 34000 → 136000 (4.00x, limit 5.00x) |
| scale | impl-methods build | 4.05x | ≤ 5x | PASS | hashes 771316 → 3127602 (4.05x, limit 5.00x) |
| scale | traits-of-one-struct check | 4.06x | ≤ 5x | PASS | hashes 601956 → 2442845 (4.06x, limit 5.00x) |
| scale | traits-of-one-struct fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 58500 → 234000 (4.00x, limit 5.00x) |
| scale | traits-of-one-struct build | 4.06x | ≤ 5x | PASS | hashes 1203268 → 4881973 (4.06x, limit 5.00x) |
| scale | impls-of-one-trait check | 4.07x | ≤ 5x | PASS | hashes 540017 → 2195179 (4.07x, limit 5.00x) |
| scale | impls-of-one-trait fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 58500 → 234000 (4.00x, limit 5.00x) |
| scale | impls-of-one-trait build | 4.04x | ≤ 5x | PASS | hashes 1528117 → 6166470 (4.04x, limit 5.00x) |
| scale | operator-impls check | 4.04x | ≤ 5x | PASS | hashes 665512 → 2690520 (4.04x, limit 5.00x) |
| scale | operator-impls fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 92000 → 368000 (4.00x, limit 5.00x) |
| scale | operator-impls build | 4.03x | ≤ 5x | PASS | hashes 1576749 → 6348855 (4.03x, limit 5.00x) |
| scale | derive-items check | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | derive-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 82000 → 328000 (4.00x, limit 5.00x) |
| scale | derive-items build | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | dyn-values check | 4.05x | ≤ 5x | PASS | hashes 727203 → 2942159 (4.05x, limit 5.00x) |
| scale | dyn-values fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 62000 → 248000 (4.00x, limit 5.00x) |
| scale | dyn-values build | 4.02x | ≤ 5x | PASS | hashes 2336315 → 9397316 (4.02x, limit 5.00x) |
| scale | consts check | 4.20x | ≤ 5x | PASS | hashes 44564 → 187078 (4.20x, limit 5.00x) |
| scale | consts fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | consts build | 4.03x | ≤ 5x | PASS | hashes 286643 → 1153953 (4.03x, limit 5.00x) |
| scale | local-items check | 4.07x | ≤ 5x | PASS | hashes 497357 → 2022689 (4.07x, limit 5.00x) |
| scale | local-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 79500 → 318000 (4.00x, limit 5.00x) |
| scale | local-items build | 4.03x | ≤ 5x | PASS | hashes 1388799 → 5593576 (4.03x, limit 5.00x) |
| scale | syntax-items check | 4.00x | ≤ 5x | PASS | item_body_checks 1900 → 7600 (4.00x, limit 5.00x) |
| scale | syntax-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 319800 → 1279200 (4.00x, limit 5.00x) |
| scale | syntax-items build | 4.00x | ≤ 5x | PASS | item_body_checks 1900 → 7600 (4.00x, limit 5.00x) |
| scale | struct-chain check | 4.16x | ≤ 5x | PASS | hashes 123745 → 515051 (4.16x, limit 5.00x) |
| scale | struct-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 21000 → 84000 (4.00x, limit 5.00x) |
| scale | struct-chain-values check | 4.09x | ≤ 5x | PASS | hashes 98241 → 401929 (4.09x, limit 5.00x) |
| scale | struct-chain-values fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | struct-chain-values build | 4.00x | ≤ 5x | PASS | scope_probes 4900 → 19600 (4.00x, limit 5.00x) |
| scale | modules check | 4.02x | ≤ 5x | PASS | hashes 816090 → 3280201 (4.02x, limit 5.00x) |
| scale | modules fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 36000 → 144000 (4.00x, limit 5.00x) |
| scale | modules build | 4.02x | ≤ 5x | PASS | hashes 1186458 → 4771855 (4.02x, limit 5.00x) |
| scale | use-names check | 4.09x | ≤ 5x | PASS | hashes 175667 → 719269 (4.09x, limit 5.00x) |
| scale | use-names fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 36000 → 144000 (4.00x, limit 5.00x) |
| scale | use-names build | 4.04x | ≤ 5x | PASS | hashes 539199 → 2178236 (4.04x, limit 5.00x) |
| scale | generic-fns check | 4.02x | ≤ 5x | PASS | hashes 270761 → 1087983 (4.02x, limit 5.00x) |
| scale | generic-fns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 41500 → 166000 (4.00x, limit 5.00x) |
| scale | generic-fns build | 4.01x | ≤ 5x | PASS | hashes 936131 → 3755944 (4.01x, limit 5.00x) |
| scale | generic-params check | 4.00x | ≤ 5x | PASS | scope_probes 800 → 3200 (4.00x, limit 5.00x) |
| scale | generic-params fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 2500 → 10000 (4.00x, limit 5.00x) |
| scale | generic-params build | 4.00x | ≤ 5x | PASS | scope_probes 800 → 3200 (4.00x, limit 5.00x) |
| scale | param-bounds check | 4.00x | ≤ 5x | PASS | scope_probes 1200 → 4800 (4.00x, limit 5.00x) |
| scale | param-bounds fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 7100 → 28400 (4.00x, limit 5.00x) |
| scale | param-bounds build | 4.00x | ≤ 5x | PASS | scope_probes 1200 → 4800 (4.00x, limit 5.00x) |
| scale | type-defaults check | 4.00x | ≤ 5x | PASS | scope_probes 31000 → 124000 (4.00x, limit 5.00x) |
| scale | type-defaults fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 118000 → 472000 (4.00x, limit 5.00x) |
| scale | type-defaults build | 4.02x | ≤ 5x | PASS | hashes 2115250 → 8498076 (4.02x, limit 5.00x) |
| scale | alias-chain check | 4.00x | ≤ 5x | PASS | scope_probes 6000 → 24000 (4.00x, limit 5.00x) |
| scale | alias-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 9200 → 36800 (4.00x, limit 5.00x) |
| scale | alias-chain build | 4.00x | ≤ 5x | PASS | scope_probes 6000 → 24000 (4.00x, limit 5.00x) |
| scale | row-chain check | 4.10x | ≤ 5x | PASS | hashes 191954 → 786094 (4.10x, limit 5.00x) |
| scale | row-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 35000 → 140000 (4.00x, limit 5.00x) |
| scale | row-chain build | 4.04x | ≤ 5x | PASS | hashes 578823 → 2339602 (4.04x, limit 5.00x) |
| scale | row-traits check | 4.00x | ≤ 5x | PASS | scope_probes 2200 → 8800 (4.00x, limit 5.00x) |
| scale | row-traits fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 7400 → 29600 (4.00x, limit 5.00x) |
| scale | row-traits build | 4.00x | ≤ 5x | PASS | scope_probes 2200 → 8800 (4.00x, limit 5.00x) |
| scale | closures check | 4.02x | ≤ 5x | PASS | hashes 157398 → 632394 (4.02x, limit 5.00x) |
| scale | closures fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 28000 → 112000 (4.00x, limit 5.00x) |
| scale | closures build | 4.01x | ≤ 5x | PASS | hashes 857585 → 3436243 (4.01x, limit 5.00x) |
| scale | generic-local-fns check | 4.09x | ≤ 5x | PASS | hashes 214117 → 876211 (4.09x, limit 5.00x) |
| scale | generic-local-fns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 42000 → 168000 (4.00x, limit 5.00x) |
| scale | generic-local-fns build | 4.02x | ≤ 5x | PASS | hashes 1135652 → 4569675 (4.02x, limit 5.00x) |
| scale | let-statements check | 4.09x | ≤ 5x | PASS | hashes 33079 → 135451 (4.09x, limit 5.00x) |
| scale | let-statements fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 20000 → 80000 (4.00x, limit 5.00x) |
| scale | let-statements build | 4.10x | ≤ 5x | PASS | hashes 285498 → 1169120 (4.10x, limit 5.00x) |
| scale | matches check | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | matches fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 47000 → 188000 (4.00x, limit 5.00x) |
| scale | matches build | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | enum-arms check | 4.28x | ≤ 5x | PASS | hashes 50828 → 217486 (4.28x, limit 5.00x) |
| scale | enum-arms fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 22500 → 90000 (4.00x, limit 5.00x) |
| scale | enum-arms build | 4.05x | ≤ 5x | PASS | hashes 217508 → 881290 (4.05x, limit 5.00x) |
| scale | tuple-patterns check | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | tuple-patterns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 27500 → 110000 (4.00x, limit 5.00x) |
| scale | tuple-patterns build | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | range-patterns check | 4.09x | ≤ 5x | PASS | hashes 225312 → 920583 (4.09x, limit 5.00x) |
| scale | range-patterns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 59000 → 236000 (4.00x, limit 5.00x) |
| scale | range-patterns build | 4.03x | ≤ 5x | PASS | hashes 922963 → 3716493 (4.03x, limit 5.00x) |
| scale | wide-struct check | 4.15x | ≤ 5x | PASS | hashes 39560 → 164008 (4.15x, limit 5.00x) |
| scale | wide-struct fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 27000 → 108000 (4.00x, limit 5.00x) |
| scale | wide-struct build | 4.02x | ≤ 5x | PASS | hashes 268529 → 1078437 (4.02x, limit 5.00x) |
| scale | call-args check | 4.15x | ≤ 5x | PASS | hashes 4156 → 17238 (4.15x, limit 5.00x) |
| scale | call-args fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 2400 → 9600 (4.00x, limit 5.00x) |
| scale | call-args build | 4.04x | ≤ 5x | PASS | hashes 23024 → 93051 (4.04x, limit 5.00x) |
| scale | binary-chain check | 4.00x | ≤ 5x | PASS | lexed_bytes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | binary-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | binary-chain build | 4.01x | ≤ 5x | PASS | hashes 37283 → 149434 (4.01x, limit 5.00x) |
| scale | interpolation check | 4.00x | ≤ 5x | PASS | lexed_bytes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | interpolation fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | interpolation build | 4.07x | ≤ 5x | PASS | hashes 890705 → 3623059 (4.07x, limit 5.00x) |
| scale | list-literal check | 4.00x | ≤ 5x | PASS | join_work 500 → 2000 (4.00x, limit 5.00x) |
| scale | list-literal fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 6000 → 24000 (4.00x, limit 5.00x) |
| scale | list-literal build | 4.08x | ≤ 5x | PASS | hashes 61126 → 249286 (4.08x, limit 5.00x) |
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
| scale | option-nest build | 4.00x | ≤ 5x | PASS | use_facts 1296 → 5184 (4.00x, limit 5.00x) |
| scale | list-type-nest check | 4.59x | ≤ 5x | PASS | hashes 1182 → 5426 (4.59x, limit 5.00x) |
| scale | list-type-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | list-type-nest build | 4.08x | ≤ 5x | PASS | hashes 5938 → 24222 (4.08x, limit 5.00x) |
| scale | generic-nest check | 4.39x | ≤ 5x | PASS | hashes 1581 → 6945 (4.39x, limit 5.00x) |
| scale | generic-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-nest build | 4.91x | ≤ 5x | PASS | hashes 6559 → 32215 (4.91x, limit 5.00x) |
| scale | paren-nest check | 3.58x | ≤ 5x | PASS | allocs 339 → 1213 (3.58x, limit 5.00x) |
| scale | paren-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | paren-nest build | 3.77x | ≤ 5x | PASS | hashes 1229 → 4631 (3.77x, limit 5.00x) |
| scale | arith-nest check | 4.01x | ≤ 5x | PASS | hashes 419 → 1679 (4.01x, limit 5.00x) |
| scale | arith-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | arith-nest build | 4.70x | ≤ 5x | PASS | hashes 6441 → 30252 (4.70x, limit 5.00x) |
| scale | bool-nest check | 3.95x | ≤ 5x | PASS | hashes 377 → 1490 (3.95x, limit 5.00x) |
| scale | bool-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | bool-nest build | 4.30x | ≤ 5x | PASS | hashes 3838 → 16493 (4.30x, limit 5.00x) |
| scale | bit-nest check | 4.00x | ≤ 5x | PASS | lexed_bytes 512 → 2048 (4.00x, limit 5.00x) |
| scale | bit-nest fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 512 → 2048 (4.00x, limit 5.00x) |
| scale | bit-nest build | 4.16x | ≤ 5x | PASS | hashes 11563 → 48067 (4.16x, limit 5.00x) |
| scale | tuple-nest check | 4.07x | ≤ 5x | PASS | hashes 1910 → 7778 (4.07x, limit 5.00x) |
| scale | tuple-nest fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 336 → 1344 (4.00x, limit 5.00x) |
| scale | tuple-nest build | 4.01x | ≤ 5x | PASS | hashes 13159 → 52826 (4.01x, limit 5.00x) |
| scale | tuple-nest-string check | 4.04x | ≤ 5x | PASS | hashes 1931 → 7801 (4.04x, limit 5.00x) |
| scale | tuple-nest-string fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 384 → 1536 (4.00x, limit 5.00x) |
| scale | tuple-nest-string build | 4.31x | ≤ 5x | PASS | control 406 → 1750 (4.31x, limit 5.00x) |
| scale | if-expr-nest check | 3.75x | ≤ 5x | PASS | hashes 361 → 1353 (3.75x, limit 5.00x) |
| scale | if-expr-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | if-expr-nest build | 3.88x | ≤ 5x | PASS | use_facts 667 → 2587 (3.88x, limit 5.00x) |
| scale | call-nest check | 3.85x | ≤ 5x | PASS | hashes 522 → 2012 (3.85x, limit 5.00x) |
| scale | call-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | call-nest build | 3.13x | ≤ 5x | PASS | hashes 4192 → 13134 (3.13x, limit 5.00x) |
| scale | index-nest check | - | ≤ 5x | PASS | no counter reached the floor |
| scale | index-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | index-nest build | 3.85x | ≤ 5x | PASS | hashes 3323 → 12791 (3.85x, limit 5.00x) |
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
| diag-location | diagnostics on the mistake's line | 98.5% | ≥ 95.0% | PASS | 67 of 68; misses: operator-line-break@9 |
| fixit-safety | fix-its that add no error | 100.0% | ≥ 100.0% | PASS | 37 of 37 safe |
| fmt | hd fmt, 10k lines | 40 ms | ≤ 200 ms | PASS |  |
| fmt | second hd fmt changes nothing | no change | idempotent | PASS |  |
| check-cost | checked run time / unchecked run time | 2.68x | ≤ 1.30x | FAIL | median of 7 interleaved paired ratios; checked 383 ms, unchecked 142 ms |
| dev-speed | geomean dev / optimized | 1.60x | ≤ 4.00x | PASS | fib 1.05x, sum 1.54x, string-build 3.37x, map 1.36x, sort 1.44x |
| dev-speed | worst case dev / optimized | 3.37x | ≤ 10.00x | PASS | string-build |

## Pillar 2

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| resources | warm check, 10k lines: CPU time | 0.0 ms | ≤ 200 ms | PASS |  |
| resources | warm check, 10k lines: peak RSS | 26.2 MB | ≤ 50.0 MB | PASS |  |
| resources | check, small, cold | 0.20 CPU-s, 91.5 MB | completes ≤ 30 s | PASS | wall 122 ms |
| resources | check, small, warm | 0.00 CPU-s, 26.0 MB | completes ≤ 30 s | PASS | wall 6.0 ms |
| resources | test, small, cold | 1.19 CPU-s, 186.8 MB | completes ≤ 30 s | PASS | wall 639 ms |
| resources | test, small, warm | 0.01 CPU-s, 46.4 MB | completes ≤ 30 s | PASS | wall 19 ms |
| resources | build, small, cold | 1.10 CPU-s, 169.7 MB | completes ≤ 30 s | PASS | wall 587 ms |
| resources | build, small, warm | 0.00 CPU-s, 26.3 MB | completes ≤ 30 s | PASS | wall 8.0 ms |
| resources | check, 10k, cold | 0.43 CPU-s, 127.4 MB | completes ≤ 30 s | PASS | wall 241 ms |
| resources | check, 10k, warm | 0.00 CPU-s, 26.2 MB | completes ≤ 30 s | PASS | wall 8.0 ms |
| resources | test, 10k, cold | 1.65 CPU-s, 228.3 MB | completes ≤ 30 s | PASS | wall 925 ms |
| resources | test, 10k, warm | 0.06 CPU-s, 62.3 MB | completes ≤ 30 s | PASS | wall 45 ms |
| resources | build, 10k, cold | 1.07 CPU-s, 175.2 MB | completes ≤ 30 s | PASS | wall 575 ms |
| resources | build, 10k, warm | 0.00 CPU-s, 26.2 MB | completes ≤ 30 s | PASS | wall 8.0 ms |
| resources | check, 50k, cold | 1.41 CPU-s, 280.6 MB | completes ≤ 150 s | PASS | wall 756 ms |
| resources | check, 50k, warm | 0.00 CPU-s, 32.0 MB | completes ≤ 150 s | PASS | wall 14 ms |
| resources | test, 50k, cold | 3.67 CPU-s, 429.6 MB | completes ≤ 150 s | PASS | wall 2147 ms |
| resources | test, 50k, warm | 0.24 CPU-s, 110.6 MB | completes ≤ 150 s | PASS | wall 158 ms |
| resources | build, 50k, cold | 1.13 CPU-s, 179.6 MB | completes ≤ 150 s | PASS | wall 618 ms |
| resources | build, 50k, warm | 0.00 CPU-s, 32.2 MB | completes ≤ 150 s | PASS | wall 12 ms |
| long-session | RSS growth, REPL inputs 100 to 1000 | 33.4 MB | ≤ 22.0 MB | FAIL | RSS 127.1 MB at input 100, 133.5 MB at input 1000; build per input 114 ms at 50, 109 ms at 1000; 4 KiB pages |
| startup | hd --version: wall time | 5.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: peak RSS | 9.8 MB | ≤ 10.0 MB | PASS |  |
| startup | hd check empty.hd, just written: wall time | 6.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: peak RSS | 17.0 MB | ≤ 10.0 MB | FAIL |  |
| startup | hd check empty.hd, settled: wall time | 6.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: peak RSS | 16.9 MB | ≤ 10.0 MB | FAIL |  |
| concurrency | p95 latency at N = 4 vs N = 1 | 1.80x | ≤ 1.50x | FAIL | p95 153 ms at N = 1; 4 cores; total CPU 420 ms |
| concurrency | p95 latency at N = 16 vs N = 1 | 2.73x | ≤ 6.00x | PASS | p95 153 ms at N = 1; 4 cores; total CPU 940 ms |
| concurrency | total CPU growth exponent, N = 1 to 16 | 0.51 | &lt; 1.00 (sublinear) | PASS | 230 ms at N = 1, 940 ms at N = 16 |
| disk | artifacts per worktree | 0.0 MB | ≤ 10.0 MB | PASS | 10 files; HD_CACHE 19.7 MB, shared per user, not counted |
| disk | toolchain, once per machine | 37.3 MB | recorded, no target | PASS | toolchain files: /home/runner/work/hd-lang/hd-lang/target/dist/hd |
| parallel-speedup | speedup, 50k lines, 4 threads vs 1 | 2.22x | ≥ 2.40x | FAIL | by --jobs |
| cache-contention | dependency cache, 8 concurrent fetches: no corruption | intact | no corruption | PASS |  |
| cache-contention | dependency cache, 8 concurrent fetches: fetched once | 2 | ≤ 2, one check's connections | PASS | connections to the remote |
| cache-contention | compilation cache, 8 concurrent checks: no corruption | intact | no corruption | PASS |  |
| cache-contention | compilation cache, 8 concurrent checks: written once | 36 files | the files of one check's cache | PASS | one check alone: 36 files |
| cache-growth | cache size after 100 edits, cap 5 MB | 4.7 MB | ≤ 5.0 MB | PASS | cap set by HD_CACHE_MAX_SIZE |
| io-per-check | source files read, warm check after one edit | 1 | ≤ 1 | PASS | 80 stat'ed; 79 source files; edited src/m039.hd |
| fetch-dedup | connections to the remote, 4 worktrees | 2 | = the first worktree's | PASS | the first worktree's: 2 |

## Pillar 3

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| proptest-perf | property cases per second | 80k/s | ≥ 100k/s | FAIL | 6000 extra cases took 75 ms; hd test, median of 3 |
| proptest-perf | time to shrink a known failure | 7.0 ms | ≤ 1000 ms | PASS | shrink=500 minus shrink=0, median of 3 |
| unit-test-perf | 1,000 unit tests, warm | 66 ms | ≤ 1000 ms | PASS | the run reports 1000 of 1000 passed |
| unit-test-perf | overhead per unit test | 0.0 ms | ≤ 1.0 ms | PASS | 100 tests: 23 ms |
| integration-test-perf | setup per integration test program | 1.5 ms | ≤ 20 ms | PASS | 10 programs: 42 ms for 21 tests, 2.0 ms per test |
| integration-test-perf | total time growth in programs | 0.609 | exponent &lt; 1 (sublinear) | PASS | beyond the 0-program run: 9.0 ms at 2, 24 ms at 10 programs |
| integration-test-perf | cost per doc test | 5.6 ms | ≤ 20 ms | PASS | 10 doc tests: 74 ms; the run reports 11 of 11 passed |
| runtime | geomean hd / Node | 0.21x | ≤ 1.50x | PASS | 5 cases |
| runtime | fib: hd / Node | 0.35x | ≤ 3.00x | PASS | hd 3.3 ms (p10 3.3, p90 3.7), Node 9.6 ms; release build, run as hd FILE.cwasm |
| runtime | sum: hd / Node | 0.06x | ≤ 3.00x | PASS | hd 3.1 ms (p10 3.1, p90 3.3), Node 53 ms; release build, run as hd FILE.cwasm |
| runtime | string-build: hd / Node | 0.15x | ≤ 3.00x | PASS | hd 1.1 ms (p10 1.1, p90 1.1), Node 6.9 ms; release build, run as hd FILE.cwasm |
| runtime | map: hd / Node | 0.62x | ≤ 3.00x | PASS | hd 4.7 ms (p10 4.6, p90 4.9), Node 7.6 ms; release build, run as hd FILE.cwasm |
| runtime | sort: hd / Node | 0.19x | ≤ 3.00x | PASS | hd 5.0 ms (p10 4.9, p90 5.0), Node 26 ms; release build, run as hd FILE.cwasm |
| allocations | counted loop, bytes per iteration | 0.00 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | list loop, bytes per iteration | 0.00 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | map loop, bytes per iteration | 0.00 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | iterator chain, bytes per iteration | 0.00 B/iter | ≤ 1 allocation (≤ 32 B/iter) | PASS | release build, run as hd FILE.wasm |
| size-startup-heap | tiny program, release Wasm size | 5102 B | ≤ 2048 B | FAIL | benchmarks: fib 4821 B, sum 4593 B, string-build 7451 B, map 6705 B, sort 11952 B |
| size-startup-heap | tiny program, start to first output | 4.0 ms | ≤ 5.0 ms | PASS | release build, run as hd FILE.cwasm |
| size-startup-heap | peak heap, map: hd / Node | 0.49x | ≤ 2.00x | PASS | hd +6.7 MB, Node +13.7 MB over an empty program |
| size-startup-heap | peak heap, string-build: hd / Node | 0.13x | ≤ 2.00x | PASS | hd +2.5 MB, Node +19.7 MB over an empty program |
| host-call-overhead | Console println, per call | 3.3 µs | ≤ 1.0 µs | FAIL | 100000 calls; release build, run as hd FILE.cwasm Timing change ≤10%: noise. |
| host-call-overhead | Fs read_text!, per call | 9.6 µs | ≤ 10 µs | PASS | 10000 calls; release build, run as hd FILE.cwasm Timing change ≤10%: noise. |
| host-call-overhead | serde boundary (list_dir!), per call | 19 µs | ≤ 5.0 µs | FAIL | 10000 calls; release build, run as hd FILE.cwasm |
| suspension-overhead | await of a ready value, per await | 0.00 ns | ≤ 100 ns | PASS | 0.00 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | all! of two ready tasks, throughput | 11.4M/s | ≥ 1.0M/s | PASS | 175 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | race! of two ready tasks, throughput | 7.7M/s | ≥ 1.0M/s | PASS | 260 ns per iteration; release build, run as hd FILE.cwasm |
| serde-throughput | JSON encode, hd / Node MB/s | 0.24x | ≥ 0.50x | FAIL | median of 7 interleaved paired ratios; hd 109 MB/s (45488 B document), Node 459 MB/s; HD work 465 ms over 1170 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| serde-throughput | JSON decode, hd / Node MB/s | 0.24x | ≥ 0.50x | FAIL | median of 7 interleaved paired ratios; hd 42 MB/s (45488 B document), Node 170 MB/s; HD work 437 ms over 420 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | string build, hd / Node MB/s | 6.49x | ≥ 0.50x | PASS | median of 7 interleaved paired ratios; hd 942 MB/s (1088890 B document), Node 145 MB/s; HD work 430 ms over 390 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | split, hd / Node MB/s | 1.51x | ≥ 0.50x | PASS | median of 7 interleaved paired ratios; hd 497 MB/s (1088890 B document), Node 331 MB/s; HD work 481 ms over 230 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | regex find_all, hd / Node MB/s | 0.45x | ≥ 0.50x | FAIL | median of 7 interleaved paired ratios; hd 48 MB/s (1088890 B document), Node 106 MB/s; HD work 542 ms over 25 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| dead-code | Wasm bytes per 1,000 lines | 5206 B | ≤ 10240 B | PASS | 11499 B at 1075 lines, 58359 B at 10076 lines; release build, run as hd FILE.wasm |
| dead-code | no unused std in the program | none | none | PASS | 908 B either way; checked sizes, and import and export names |
| long-run-memory | RSS growth after warm-up, 1 min | 0.0 MB | ≤ 10.0 MB | PASS | 13904000 requests; RSS 25.8 MB after warm-up, 25.8 MB at the end; release build, run as hd FILE.cwasm |

## Correctness gate

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| conformance | pass rate, known failures excluded | 100.0% | ≥ 100.0% | PASS | 10350 of 10350 unlisted cases passed |
| conformance | listed known failures | 0 | ≤ 0 | PASS | KNOWN_FAILURES.tsv |
| incremental-soundness | incremental equals clean, after each edit | 100.0% | ≥ 100.0% | PASS | 20 of 20 runs matched over 16 edits |

## Recent runs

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
- [2026-11-29T20](daily/2026-11-29T20.json)
- [2026-11-29T04](daily/2026-11-29T04.json)
- [2026-11-28T20](daily/2026-11-28T20.json)
- [2026-11-28T05](daily/2026-11-28T05.json)
- [2026-11-27T21](daily/2026-11-27T21.json)
