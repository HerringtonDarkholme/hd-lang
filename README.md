# Daily goal metrics

Finished: 2026-12-20T03:06:37.133Z. Commit: ceda02d5db1da0074035d2b0ba69130b0ddda61e.
Machine: ubuntu-latest, 4 CPUs (AMD EPYC 9V74 80-Core Processor).
Compiler: target/dist/hd.

305 passed, 14 failed, 0 n/a.

Timing movements of 10% or less are flagged as noise, not regressions.

## Changed since the previous run

- edit-latency: p50 check after an edit: pass 39 ms → pass 31 ms
- edit-latency: p95 check after an edit: pass 43 ms → pass 34 ms
- cold-check: median cold check, 10k lines: pass 250 ms → pass 196 ms
- test-latency: median edit-then-test: pass 111 ms → pass 87 ms
- pathological: overlapping-from: time at 4x: pass 65 ms → pass 51 ms
- pathological: deep-blocks: time at 4x: pass 37 ms → pass 31 ms
- pathological: deep-parens: time at 4x: pass 38 ms → pass 29 ms
- pathological: deep-parens: peak RSS at 4x: pass 65.5 MB → pass 72.9 MB
- pathological: method-chain: time at 4x: pass 43 ms → pass 33 ms
- pathological: iterator-chain: time at 4x: pass 45 ms → pass 37 ms
- pathological: wide-list-literal: time at 4x: pass 156 ms → pass 119 ms
- pathological: large-enum-match: time at 4x: pass 45 ms → pass 34 ms
- pathological: deep-generic: time at 4x: pass 35 ms → pass 31 ms
- pathological: question-chain: time at 4x: pass 43 ms → pass 35 ms
- pathological: big-file: time at 4x: pass 308 ms → pass 255 ms
- fmt: hd fmt, 10k lines: pass 39 ms → pass 31 ms
- long-session: RSS growth, REPL inputs 100 to 1000: pass 16.3 MB → pass 2.9 MB
- startup: hd --version: peak RSS: pass 9.9 MB → fail 10.4 MB
- startup: hd check empty.hd, just written: wall time: pass 5.0 ms → pass 4.0 ms
- proptest-perf: property cases per second: fail 67k/s → fail 85k/s
- proptest-perf: time to shrink a known failure: pass 12 ms → pass 6.0 ms
- unit-test-perf: 1,000 unit tests, warm: pass 53 ms → pass 41 ms
- integration-test-perf: setup per integration test program: pass 1.8 ms → pass 1.1 ms
- integration-test-perf: cost per doc test: pass 4.8 ms → pass 3.9 ms
- allocations: iterator chain, bytes per iteration: pass 0.00 B/iter → pass 0.02 B/iter
- size-startup-heap: tiny program, start to first output: pass 3.0 ms → pass 2.0 ms
- host-call-overhead: Console println, per call: fail 3.4 µs → fail 2.9 µs
- host-call-overhead: Fs read_text!, per call: fail 11 µs → pass 8.9 µs
- host-call-overhead: serde boundary (list_dir!), per call: fail 21 µs → fail 16 µs
- suspension-overhead: await of a ready value, per await: pass 5.0 ns → pass 0.00 ns
- suspension-overhead: all! of two ready tasks, throughput: pass 11.8M/s → pass 15.4M/s
- suspension-overhead: race! of two ready tasks, throughput: pass 7.5M/s → pass 9.8M/s

## Pillar 1

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| edit-latency | p50 check after an edit | 31 ms | ≤ 50 ms | PASS |  |
| edit-latency | p95 check after an edit | 34 ms | ≤ 200 ms | PASS |  |
| cold-check | median cold check, 10k lines | 196 ms | ≤ 1000 ms | PASS |  |
| test-latency | median edit-then-test | 87 ms | ≤ 300 ms | PASS |  |
| mistakes | programs with exactly one diagnostic | 100.0% | ≥ 95.0% | PASS | 67 of 67 |
| mistakes | one diagnostic with the expected code | 100.0% | ≥ 95.0% | PASS | 67 of 67 |
| mistakes | fix-it makes hd check pass | 53.7% | ≥ 80.0% | FAIL | 36 of 67 resolved; 36 offered a fix-it |
| mistakes | largest diagnostic text (bytes / 4) | 70 tokens | ≤ 60 tokens | FAIL | largest: mut-on-binding-type; median 35 tokens, 140 B; 63 of 67 within |
| mistakes | largest diagnostic JSON (bytes / 4) | 184 tokens | ≤ 60 tokens | FAIL | largest: interpolate-optional, 735 B; median 76 tokens, 303 B; 67 diagnostics |
| answer-size | hd doc of a data type | - | ≤ 1000 B | FAIL | hd doc failed: error: `hd doc m001.Item1`: no documented item has this name; candidates: pkg |
| answer-size | one failing hd test, text | 319 B | ≤ 800 B | PASS |  |
| answer-size | one failing test, JSON object | 139 B | ≤ 400 B | PASS |  |
| answer-size | one diagnostic, JSON object | 159 B | ≤ 600 B | PASS |  |
| determinism | inputs with byte-identical output | 8 of 8 | all identical | PASS |  |
| pathological | overlapping-from: time at 4x | 51 ms | ≤ 2000 ms | PASS |  |
| pathological | overlapping-from: peak RSS at 4x | 81.2 MB | ≤ 200.0 MB | PASS |  |
| pathological | overlapping-from: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 39.0 → 51.0 ms, start-up 31.0 ms |
| pathological | deep-blocks: time at 4x | 31 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-blocks: peak RSS at 4x | 69.4 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-blocks: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 25.0 → 31.0 ms, start-up 31.0 ms |
| pathological | deep-parens: time at 4x | 29 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-parens: peak RSS at 4x | 72.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-parens: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 28.0 → 29.0 ms, start-up 31.0 ms |
| pathological | method-chain: time at 4x | 33 ms | ≤ 2000 ms | PASS |  |
| pathological | method-chain: peak RSS at 4x | 70.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | method-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 31.0 → 33.0 ms, start-up 31.0 ms |
| pathological | iterator-chain: time at 4x | 37 ms | ≤ 2000 ms | PASS |  |
| pathological | iterator-chain: peak RSS at 4x | 71.1 MB | ≤ 200.0 MB | PASS |  |
| pathological | iterator-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 33.0 → 37.0 ms, start-up 31.0 ms |
| pathological | wide-list-literal: time at 4x | 119 ms | ≤ 2000 ms | PASS |  |
| pathological | wide-list-literal: peak RSS at 4x | 98.8 MB | ≤ 200.0 MB | PASS |  |
| pathological | wide-list-literal: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 79.0 → 119.0 ms, start-up 31.0 ms |
| pathological | large-enum-match: time at 4x | 34 ms | ≤ 2000 ms | PASS |  |
| pathological | large-enum-match: peak RSS at 4x | 73.1 MB | ≤ 200.0 MB | PASS |  |
| pathological | large-enum-match: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 30.0 → 34.0 ms, start-up 31.0 ms |
| pathological | deep-generic: time at 4x | 31 ms | ≤ 2000 ms | PASS |  |
| pathological | deep-generic: peak RSS at 4x | 70.8 MB | ≤ 200.0 MB | PASS |  |
| pathological | deep-generic: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 28.0 → 31.0 ms, start-up 31.0 ms |
| pathological | question-chain: time at 4x | 35 ms | ≤ 2000 ms | PASS |  |
| pathological | question-chain: peak RSS at 4x | 72.3 MB | ≤ 200.0 MB | PASS |  |
| pathological | question-chain: growth exponent | noise | ≤ 1.3 | PASS | 2x→4x; 31.0 → 35.0 ms, start-up 31.0 ms |
| pathological | big-file: time at 4x | 255 ms | ≤ 2000 ms | PASS |  |
| pathological | big-file: peak RSS at 4x | 118.9 MB | ≤ 200.0 MB | PASS |  |
| pathological | big-file: growth exponent | 1.05 | ≤ 1.30 | PASS | 2x→4x; 139.0 → 255.0 ms, start-up 31.0 ms |
| scale | fn-items check | 4.07x | ≤ 5x | PASS | hashes 157122 → 640241 (4.07x, limit 5.00x) |
| scale | fn-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 24500 → 98000 (4.00x, limit 5.00x) |
| scale | fn-items build | 4.04x | ≤ 5x | PASS | hashes 507626 → 2052921 (4.04x, limit 5.00x) |
| scale | bang-chain check | 4.07x | ≤ 5x | PASS | hashes 152703 → 622133 (4.07x, limit 5.00x) |
| scale | bang-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 20500 → 82000 (4.00x, limit 5.00x) |
| scale | bang-chain build | 4.05x | ≤ 5x | PASS | hashes 471743 → 1909394 (4.05x, limit 5.00x) |
| scale | struct-items check | 4.10x | ≤ 5x | PASS | hashes 165890 → 680222 (4.10x, limit 5.00x) |
| scale | struct-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 48000 → 192000 (4.00x, limit 5.00x) |
| scale | struct-items build | 4.03x | ≤ 5x | PASS | hashes 687126 → 2766317 (4.03x, limit 5.00x) |
| scale | enum-items check | 4.07x | ≤ 5x | PASS | hashes 428388 → 1742124 (4.07x, limit 5.00x) |
| scale | enum-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 94000 → 376000 (4.00x, limit 5.00x) |
| scale | enum-items build | 4.03x | ≤ 5x | PASS | hashes 1403276 → 5652602 (4.03x, limit 5.00x) |
| scale | trait-items check | 4.02x | ≤ 5x | PASS | hashes 778647 → 3128183 (4.02x, limit 5.00x) |
| scale | trait-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 90000 → 360000 (4.00x, limit 5.00x) |
| scale | trait-items build | 4.03x | ≤ 5x | PASS | hashes 1677648 → 6758862 (4.03x, limit 5.00x) |
| scale | impl-methods check | 4.10x | ≤ 5x | PASS | hashes 246231 → 1008657 (4.10x, limit 5.00x) |
| scale | impl-methods fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 34000 → 136000 (4.00x, limit 5.00x) |
| scale | impl-methods build | 4.05x | ≤ 5x | PASS | hashes 739357 → 2992815 (4.05x, limit 5.00x) |
| scale | traits-of-one-struct check | 4.05x | ≤ 5x | PASS | hashes 549956 → 2226861 (4.05x, limit 5.00x) |
| scale | traits-of-one-struct fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 58500 → 234000 (4.00x, limit 5.00x) |
| scale | traits-of-one-struct build | 4.05x | ≤ 5x | PASS | hashes 1142717 → 4632577 (4.05x, limit 5.00x) |
| scale | impls-of-one-trait check | 4.07x | ≤ 5x | PASS | hashes 491527 → 1998761 (4.07x, limit 5.00x) |
| scale | impls-of-one-trait fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 58500 → 234000 (4.00x, limit 5.00x) |
| scale | impls-of-one-trait build | 4.03x | ≤ 5x | PASS | hashes 1465114 → 5907630 (4.03x, limit 5.00x) |
| scale | operator-impls check | 4.05x | ≤ 5x | PASS | hashes 617725 → 2501907 (4.05x, limit 5.00x) |
| scale | operator-impls fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 92000 → 368000 (4.00x, limit 5.00x) |
| scale | operator-impls build | 4.03x | ≤ 5x | PASS | hashes 1499883 → 6047651 (4.03x, limit 5.00x) |
| scale | derive-items check | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | derive-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 82000 → 328000 (4.00x, limit 5.00x) |
| scale | derive-items build | 4.00x | ≤ 5x | PASS | trait_lookup 23498 → 93998 (4.00x, limit 5.00x) |
| scale | dyn-values check | 4.04x | ≤ 5x | PASS | hashes 741418 → 2998243 (4.04x, limit 5.00x) |
| scale | dyn-values fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 62000 → 248000 (4.00x, limit 5.00x) |
| scale | dyn-values build | 4.00x | ≤ 5x | PASS | scope_probes 10500 → 42000 (4.00x, limit 5.00x) |
| scale | consts check | 4.10x | ≤ 5x | PASS | hashes 43415 → 177855 (4.10x, limit 5.00x) |
| scale | consts fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | consts build | 4.03x | ≤ 5x | PASS | hashes 246876 → 994055 (4.03x, limit 5.00x) |
| scale | local-items check | 4.04x | ≤ 5x | PASS | hashes 482161 → 1949852 (4.04x, limit 5.00x) |
| scale | local-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 79500 → 318000 (4.00x, limit 5.00x) |
| scale | local-items build | 4.03x | ≤ 5x | PASS | hashes 1357935 → 5466337 (4.03x, limit 5.00x) |
| scale | syntax-items check | 4.00x | ≤ 5x | PASS | item_body_checks 1900 → 7600 (4.00x, limit 5.00x) |
| scale | syntax-items fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 321000 → 1284000 (4.00x, limit 5.00x) |
| scale | syntax-items build | 4.00x | ≤ 5x | PASS | item_body_checks 1900 → 7600 (4.00x, limit 5.00x) |
| scale | struct-chain check | 4.11x | ≤ 5x | PASS | hashes 107715 → 442802 (4.11x, limit 5.00x) |
| scale | struct-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 21000 → 84000 (4.00x, limit 5.00x) |
| scale | struct-chain-values check | 4.05x | ≤ 5x | PASS | hashes 91430 → 370313 (4.05x, limit 5.00x) |
| scale | struct-chain-values fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 15000 → 60000 (4.00x, limit 5.00x) |
| scale | struct-chain-values build | 4.00x | ≤ 5x | PASS | hashes 220145 → 881344 (4.00x, limit 5.00x) |
| scale | modules check | 4.03x | ≤ 5x | PASS | hashes 613923 → 2475332 (4.03x, limit 5.00x) |
| scale | modules fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 36000 → 144000 (4.00x, limit 5.00x) |
| scale | modules build | 4.03x | ≤ 5x | PASS | hashes 971115 → 3917299 (4.03x, limit 5.00x) |
| scale | use-names check | 4.06x | ≤ 5x | PASS | hashes 160369 → 651477 (4.06x, limit 5.00x) |
| scale | use-names fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 36000 → 144000 (4.00x, limit 5.00x) |
| scale | use-names build | 4.04x | ≤ 5x | PASS | hashes 511177 → 2064814 (4.04x, limit 5.00x) |
| scale | generic-fns check | 4.09x | ≤ 5x | PASS | hashes 233280 → 953494 (4.09x, limit 5.00x) |
| scale | generic-fns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 41500 → 166000 (4.00x, limit 5.00x) |
| scale | generic-fns build | 4.03x | ≤ 5x | PASS | hashes 880692 → 3551632 (4.03x, limit 5.00x) |
| scale | generic-params check | 4.01x | ≤ 5x | PASS | hashes 8933 → 35783 (4.01x, limit 5.00x) |
| scale | generic-params fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 1800 → 7200 (4.00x, limit 5.00x) |
| scale | generic-params build | 4.00x | ≤ 5x | PASS | scope_probes 500 → 2000 (4.00x, limit 5.00x) |
| scale | param-bounds check | 4.06x | ≤ 5x | PASS | hashes 41132 → 166941 (4.06x, limit 5.00x) |
| scale | param-bounds fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 7100 → 28400 (4.00x, limit 5.00x) |
| scale | param-bounds build | 4.05x | ≤ 5x | PASS | hashes 52105 → 210820 (4.05x, limit 5.00x) |
| scale | type-defaults check | 4.00x | ≤ 5x | PASS | allocs 588235 → 2354079 (4.00x, limit 5.00x) |
| scale | type-defaults fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 118000 → 472000 (4.00x, limit 5.00x) |
| scale | type-defaults build | 4.01x | ≤ 5x | PASS | hashes 1903724 → 7637970 (4.01x, limit 5.00x) |
| scale | alias-chain check | 4.00x | ≤ 5x | PASS | type_nodes 2999 → 11999 (4.00x, limit 5.00x) |
| scale | alias-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 9200 → 36800 (4.00x, limit 5.00x) |
| scale | alias-chain build | 4.00x | ≤ 5x | PASS | type_nodes 2999 → 11999 (4.00x, limit 5.00x) |
| scale | row-chain check | 4.07x | ≤ 5x | PASS | hashes 173447 → 705387 (4.07x, limit 5.00x) |
| scale | row-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 35000 → 140000 (4.00x, limit 5.00x) |
| scale | row-chain build | 4.04x | ≤ 5x | PASS | hashes 552758 → 2232468 (4.04x, limit 5.00x) |
| scale | row-traits check | 4.00x | ≤ 5x | PASS | scope_probes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | row-traits fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 7400 → 29600 (4.00x, limit 5.00x) |
| scale | row-traits build | 4.00x | ≤ 5x | PASS | scope_probes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | closures check | 4.01x | ≤ 5x | PASS | hashes 168801 → 677719 (4.01x, limit 5.00x) |
| scale | closures fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 28000 → 112000 (4.00x, limit 5.00x) |
| scale | closures build | 4.01x | ≤ 5x | PASS | hashes 800373 → 3209865 (4.01x, limit 5.00x) |
| scale | generic-local-fns check | 4.07x | ≤ 5x | PASS | hashes 194139 → 789380 (4.07x, limit 5.00x) |
| scale | generic-local-fns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 42000 → 168000 (4.00x, limit 5.00x) |
| scale | generic-local-fns build | 4.02x | ≤ 5x | PASS | hashes 1098847 → 4417837 (4.02x, limit 5.00x) |
| scale | let-statements check | 4.10x | ≤ 5x | PASS | hashes 32294 → 132545 (4.10x, limit 5.00x) |
| scale | let-statements fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 20000 → 80000 (4.00x, limit 5.00x) |
| scale | let-statements build | 4.10x | ≤ 5x | PASS | hashes 286292 → 1172559 (4.10x, limit 5.00x) |
| scale | matches check | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | matches fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 47000 → 188000 (4.00x, limit 5.00x) |
| scale | matches build | 4.00x | ≤ 5x | PASS | scope_probes 1000 → 4000 (4.00x, limit 5.00x) |
| scale | enum-arms check | 4.15x | ≤ 5x | PASS | hashes 53112 → 220514 (4.15x, limit 5.00x) |
| scale | enum-arms fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 22500 → 90000 (4.00x, limit 5.00x) |
| scale | enum-arms build | 4.04x | ≤ 5x | PASS | hashes 220833 → 891715 (4.04x, limit 5.00x) |
| scale | tuple-patterns check | 4.06x | ≤ 5x | PASS | hashes 94272 → 383138 (4.06x, limit 5.00x) |
| scale | tuple-patterns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 27500 → 110000 (4.00x, limit 5.00x) |
| scale | tuple-patterns build | 4.01x | ≤ 5x | PASS | hashes 472466 → 1895045 (4.01x, limit 5.00x) |
| scale | range-patterns check | 4.06x | ≤ 5x | PASS | hashes 217816 → 883413 (4.06x, limit 5.00x) |
| scale | range-patterns fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 59000 → 236000 (4.00x, limit 5.00x) |
| scale | range-patterns build | 4.02x | ≤ 5x | PASS | hashes 895253 → 3602434 (4.02x, limit 5.00x) |
| scale | wide-struct check | 4.11x | ≤ 5x | PASS | hashes 44280 → 182210 (4.11x, limit 5.00x) |
| scale | wide-struct fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 27000 → 108000 (4.00x, limit 5.00x) |
| scale | wide-struct build | 4.02x | ≤ 5x | PASS | hashes 262794 → 1055210 (4.02x, limit 5.00x) |
| scale | call-args check | 4.00x | ≤ 5x | PASS | type_nodes 400 → 1600 (4.00x, limit 5.00x) |
| scale | call-args fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 400 → 1600 (4.00x, limit 5.00x) |
| scale | call-args build | 4.00x | ≤ 5x | PASS | lexed_bytes 400 → 1600 (4.00x, limit 5.00x) |
| scale | binary-chain check | 4.00x | ≤ 5x | PASS | lexed_bytes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | binary-chain fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 2000 → 8000 (4.00x, limit 5.00x) |
| scale | binary-chain build | 4.01x | ≤ 5x | PASS | use_facts 6988 → 27988 (4.01x, limit 5.00x) |
| scale | interpolation check | 4.00x | ≤ 5x | PASS | lexed_bytes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | interpolation fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 1500 → 6000 (4.00x, limit 5.00x) |
| scale | interpolation build | 4.07x | ≤ 5x | PASS | hashes 880931 → 3583278 (4.07x, limit 5.00x) |
| scale | list-literal check | 4.00x | ≤ 5x | PASS | hashes 69367 → 277505 (4.00x, limit 5.00x) |
| scale | list-literal fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 6000 → 24000 (4.00x, limit 5.00x) |
| scale | list-literal build | 4.00x | ≤ 5x | PASS | hashes 538072 → 2153358 (4.00x, limit 5.00x) |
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
| scale | option-nest check | 4.19x | ≤ 5x | PASS | hashes 1813 → 7592 (4.19x, limit 5.00x) |
| scale | option-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | option-nest build | 4.02x | ≤ 5x | PASS | hashes 12487 → 50165 (4.02x, limit 5.00x) |
| scale | list-type-nest check | 4.11x | ≤ 5x | PASS | hashes 6001 → 24642 (4.11x, limit 5.00x) |
| scale | list-type-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | list-type-nest build | 4.69x | ≤ 5x | PASS | hashes 415638 → 1949021 (4.69x, limit 5.00x) |
| scale | generic-nest check | 4.30x | ≤ 5x | PASS | hashes 1160 → 4987 (4.30x, limit 5.00x) |
| scale | generic-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | generic-nest build | 4.84x | ≤ 5x | PASS | hashes 6346 → 30744 (4.84x, limit 5.00x) |
| scale | paren-nest check | 3.74x | ≤ 5x | PASS | allocs 370 → 1385 (3.74x, limit 5.00x) |
| scale | paren-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | paren-nest build | 3.99x | ≤ 5x | PASS | hashes 967 → 3859 (3.99x, limit 5.00x) |
| scale | arith-nest check | 4.00x | ≤ 5x | PASS | hashes 419 → 1676 (4.00x, limit 5.00x) |
| scale | arith-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | arith-nest build | 4.03x | ≤ 5x | PASS | use_facts 1108 → 4468 (4.03x, limit 5.00x) |
| scale | bool-nest check | 3.95x | ≤ 5x | PASS | hashes 377 → 1489 (3.95x, limit 5.00x) |
| scale | bool-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | bool-nest build | 4.23x | ≤ 5x | PASS | hashes 3553 → 15016 (4.23x, limit 5.00x) |
| scale | bit-nest check | 4.00x | ≤ 5x | PASS | lexed_bytes 512 → 2048 (4.00x, limit 5.00x) |
| scale | bit-nest fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 512 → 2048 (4.00x, limit 5.00x) |
| scale | bit-nest build | 4.02x | ≤ 5x | PASS | use_facts 2004 → 8052 (4.02x, limit 5.00x) |
| scale | tuple-nest check | 4.04x | ≤ 5x | PASS | hashes 2051 → 8289 (4.04x, limit 5.00x) |
| scale | tuple-nest fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 336 → 1344 (4.00x, limit 5.00x) |
| scale | tuple-nest build | 4.00x | ≤ 5x | PASS | lexed_bytes 336 → 1344 (4.00x, limit 5.00x) |
| scale | tuple-nest-string check | 4.01x | ≤ 5x | PASS | hashes 2070 → 8309 (4.01x, limit 5.00x) |
| scale | tuple-nest-string fmt | 4.00x | ≤ 5x | PASS | lexed_bytes 384 → 1536 (4.00x, limit 5.00x) |
| scale | tuple-nest-string build | 4.31x | ≤ 5x | PASS | control 406 → 1750 (4.31x, limit 5.00x) |
| scale | if-expr-nest check | 3.75x | ≤ 5x | PASS | hashes 360 → 1351 (3.75x, limit 5.00x) |
| scale | if-expr-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | if-expr-nest build | 3.87x | ≤ 5x | PASS | use_facts 718 → 2782 (3.87x, limit 5.00x) |
| scale | call-nest check | 3.83x | ≤ 5x | PASS | hashes 528 → 2021 (3.83x, limit 5.00x) |
| scale | call-nest fmt | - | ≤ 5x | PASS | no counter reached the floor |
| scale | call-nest build | 3.18x | ≤ 5x | PASS | hashes 3898 → 12385 (3.18x, limit 5.00x) |
| scale | index-nest check | 4.01x | ≤ 5x | PASS | hashes 3987 → 15972 (4.01x, limit 5.00x) |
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
| fmt | hd fmt, 10k lines | 31 ms | ≤ 200 ms | PASS |  |
| fmt | second hd fmt changes nothing | no change | idempotent | PASS |  |
| check-cost | checked run time / unchecked run time | 2.87x | ≤ 1.30x | FAIL | median of 7 interleaved paired ratios; checked 330 ms, unchecked 115 ms |
| dev-speed | geomean dev / optimized | 2.18x | ≤ 4.00x | PASS | fib 1.02x, sum 2.59x, string-build 3.42x, map 3.04x, sort 1.81x |
| dev-speed | worst case dev / optimized | 3.42x | ≤ 10.00x | PASS | string-build |

## Pillar 2

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| resources | warm check, 10k lines: CPU time | 0.0 ms | ≤ 200 ms | PASS |  |
| resources | warm check, 10k lines: peak RSS | 27.4 MB | ≤ 50.0 MB | PASS |  |
| resources | check, small, cold | 0.16 CPU-s, 97.7 MB | completes ≤ 30 s | PASS | wall 102 ms |
| resources | check, small, warm | 0.00 CPU-s, 27.9 MB | completes ≤ 30 s | PASS | wall 5.0 ms |
| resources | test, small, cold | 1.02 CPU-s, 184.5 MB | completes ≤ 30 s | PASS | wall 558 ms |
| resources | test, small, warm | 0.00 CPU-s, 44.3 MB | completes ≤ 30 s | PASS | wall 15 ms |
| resources | build, small, cold | 0.95 CPU-s, 171.3 MB | completes ≤ 30 s | PASS | wall 509 ms |
| resources | build, small, warm | 0.00 CPU-s, 27.3 MB | completes ≤ 30 s | PASS | wall 6.0 ms |
| resources | check, 10k, cold | 0.35 CPU-s, 117.9 MB | completes ≤ 30 s | PASS | wall 200 ms |
| resources | check, 10k, warm | 0.00 CPU-s, 27.4 MB | completes ≤ 30 s | PASS | wall 7.0 ms |
| resources | test, 10k, cold | 1.62 CPU-s, 235.2 MB | completes ≤ 30 s | PASS | wall 932 ms |
| resources | test, 10k, warm | 0.04 CPU-s, 67.5 MB | completes ≤ 30 s | PASS | wall 31 ms |
| resources | build, 10k, cold | 0.93 CPU-s, 173.5 MB | completes ≤ 30 s | PASS | wall 502 ms |
| resources | build, 10k, warm | 0.00 CPU-s, 27.3 MB | completes ≤ 30 s | PASS | wall 7.0 ms |
| resources | check, 50k, cold | 1.15 CPU-s, 192.2 MB | completes ≤ 150 s | PASS | wall 615 ms |
| resources | check, 50k, warm | 0.00 CPU-s, 33.9 MB | completes ≤ 150 s | PASS | wall 10 ms |
| resources | test, 50k, cold | 4.49 CPU-s, 460.6 MB | completes ≤ 150 s | PASS | wall 2727 ms |
| resources | test, 50k, warm | 0.18 CPU-s, 116.9 MB | completes ≤ 150 s | PASS | wall 104 ms |
| resources | build, 50k, cold | 0.96 CPU-s, 186.6 MB | completes ≤ 150 s | PASS | wall 524 ms |
| resources | build, 50k, warm | 0.00 CPU-s, 33.6 MB | completes ≤ 150 s | PASS | wall 11 ms |
| resources | check --tests, num-hd, 2 workers, cold | 820 ms, 128.8 MB | completes ≤ 150 s | PASS | wall and peak RSS, median of 3 |
| resources | check --tests, num-hd, 2 workers, warm | 33 ms, 27.0 MB | completes ≤ 150 s | PASS | wall and peak RSS, median of 3 |
| resources | check --tests, num-hd, 2 workers, edit | 175 ms, 96.4 MB | completes ≤ 150 s | PASS | wall and peak RSS, median of 3 |
| long-session | RSS growth, REPL inputs 100 to 1000 | 2.9 MB | ≤ 22.0 MB | PASS | RSS 149.2 MB at input 100, 150.2 MB at input 1000; build per input 87 ms at 50, 74 ms at 1000; 4 KiB pages |
| startup | hd --version: wall time | 3.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd --version: peak RSS | 10.4 MB | ≤ 10.0 MB | FAIL |  |
| startup | hd check empty.hd, just written: wall time | 4.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, just written: peak RSS | 18.1 MB | ≤ 10.0 MB | FAIL |  |
| startup | hd check empty.hd, settled: wall time | 4.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: CPU time | 0.0 ms | ≤ 20 ms | PASS |  |
| startup | hd check empty.hd, settled: peak RSS | 18.1 MB | ≤ 10.0 MB | FAIL |  |
| concurrency | script | - | completes | FAIL | metric worker ended before replying |
| disk | artifacts per worktree | 0.0 MB | ≤ 10.0 MB | PASS | 10 files; HD_CACHE 17.4 MB, shared per user, not counted |
| disk | toolchain, once per machine | 40.8 MB | recorded, no target | PASS | toolchain files: /home/runner/work/hd-lang/hd-lang/target/dist/hd |
| parallel-speedup | speedup, 50k lines, 4 threads on 2 cores vs 1 | 2.42x | ≥ 1.20x | PASS | by --jobs |
| cache-contention | dependency cache, 8 concurrent fetches: no corruption | intact | no corruption | PASS |  |
| cache-contention | dependency cache, 8 concurrent fetches: fetched once | 2 | ≤ 2, one check's connections | PASS | connections to the remote |
| cache-contention | compilation cache, 8 concurrent checks: no corruption | intact | no corruption | PASS |  |
| cache-contention | compilation cache, 8 concurrent checks: written once | 36 files | the files of one check's cache | PASS | one check alone: 36 files |
| cache-growth | cache size after 100 edits, cap 5 MB | 4.5 MB | ≤ 5.0 MB | PASS | cap set by HD_CACHE_MAX_SIZE |
| io-per-check | source files read, warm check after one edit | 1 | ≤ 1 | PASS | 80 stat'ed; 79 source files; edited src/m039.hd |
| fetch-dedup | connections to the remote, 4 worktrees | 2 | = the first worktree's | PASS | the first worktree's: 2 |

## Pillar 3

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| proptest-perf | property cases per second | 85k/s | ≥ 100k/s | FAIL | 6000 extra cases took 71 ms; hd test, median of 3 |
| proptest-perf | time to shrink a known failure | 6.0 ms | ≤ 1000 ms | PASS | shrink=500 minus shrink=0, median of 3 |
| unit-test-perf | 1,000 unit tests, warm | 41 ms | ≤ 1000 ms | PASS | the run reports 1000 of 1000 passed |
| unit-test-perf | overhead per unit test | 0.0 ms | ≤ 1.0 ms | PASS | 100 tests: 13 ms |
| integration-test-perf | setup per integration test program | 1.1 ms | ≤ 20 ms | PASS | 10 programs: 26 ms for 21 tests, 1.2 ms per test |
| integration-test-perf | total time growth in programs | 0.569 | exponent &lt; 1 (sublinear) | PASS | beyond the 0-program run: 6.0 ms at 2, 15 ms at 10 programs |
| integration-test-perf | cost per doc test | 3.9 ms | ≤ 20 ms | PASS | 10 doc tests: 47 ms; the run reports 11 of 11 passed |
| runtime | geomean hd / Node | 0.19x | ≤ 1.50x | PASS | 5 cases |
| runtime | fib: hd / Node | 0.38x | ≤ 3.00x | PASS | hd 2.9 ms (p10 2.9, p90 2.9), Node 7.7 ms; release build, run as hd FILE.cwasm |
| runtime | sum: hd / Node | 0.06x | ≤ 3.00x | PASS | hd 2.7 ms (p10 2.7, p90 2.9), Node 43 ms; release build, run as hd FILE.cwasm |
| runtime | string-build: hd / Node | 0.13x | ≤ 3.00x | PASS | hd 0.7 ms (p10 0.7, p90 0.7), Node 5.2 ms; release build, run as hd FILE.cwasm |
| runtime | map: hd / Node | 0.40x | ≤ 3.00x | PASS | hd 2.3 ms (p10 2.3, p90 2.4), Node 5.9 ms; release build, run as hd FILE.cwasm |
| runtime | sort: hd / Node | 0.23x | ≤ 3.00x | PASS | hd 4.3 ms (p10 4.3, p90 4.5), Node 19 ms; release build, run as hd FILE.cwasm |
| allocations | counted loop, bytes per iteration | 0.00 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | list loop, bytes per iteration | 0.00 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | map loop, bytes per iteration | 0.00 B/iter | 0 allocations (&lt; 1 B/iter) | PASS | release build, run as hd FILE.wasm |
| allocations | iterator chain, bytes per iteration | 0.02 B/iter | ≤ 1 allocation (≤ 32 B/iter) | PASS | release build, run as hd FILE.wasm |
| size-startup-heap | tiny program, release Wasm size | 4871 B | ≤ 2048 B | FAIL | benchmarks: fib 4720 B, sum 4550 B, string-build 7706 B, map 8052 B, sort 12209 B |
| size-startup-heap | tiny program, start to first output | 2.0 ms | ≤ 5.0 ms | PASS | release build, run as hd FILE.cwasm |
| size-startup-heap | peak heap, map: hd / Node | 0.51x | ≤ 2.00x | PASS | hd +7.2 MB, Node +14.1 MB over an empty program |
| size-startup-heap | peak heap, string-build: hd / Node | 0.12x | ≤ 2.00x | PASS | hd +2.5 MB, Node +20.1 MB over an empty program |
| host-call-overhead | Console println, per call | 2.9 µs | ≤ 1.0 µs | FAIL | 100000 calls; release build, run as hd FILE.cwasm |
| host-call-overhead | Fs read_text!, per call | 8.9 µs | ≤ 10 µs | PASS | 10000 calls; release build, run as hd FILE.cwasm |
| host-call-overhead | serde boundary (list_dir!), per call | 16 µs | ≤ 5.0 µs | FAIL | 10000 calls; release build, run as hd FILE.cwasm |
| suspension-overhead | await of a ready value, per await | 0.00 ns | ≤ 100 ns | PASS | 0.00 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | all! of two ready tasks, throughput | 15.4M/s | ≥ 1.0M/s | PASS | 130 ns per iteration; release build, run as hd FILE.cwasm |
| suspension-overhead | race! of two ready tasks, throughput | 9.8M/s | ≥ 1.0M/s | PASS | 205 ns per iteration; release build, run as hd FILE.cwasm |
| serde-throughput | JSON encode, hd / Node MB/s | 0.42x | ≥ 0.50x | FAIL | median of 7 interleaved paired ratios; hd 255 MB/s (45488 B document), Node 608 MB/s; HD work 429 ms over 2520 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| serde-throughput | JSON decode, hd / Node MB/s | 0.54x | ≥ 0.50x | PASS | median of 7 interleaved paired ratios; hd 123 MB/s (45488 B document), Node 232 MB/s; HD work 411 ms over 1170 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | string build, hd / Node MB/s | 7.98x | ≥ 0.50x | PASS | median of 7 interleaved paired ratios; hd 1487 MB/s (1088890 B document), Node 183 MB/s; HD work 391 ms over 560 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | split, hd / Node MB/s | 1.37x | ≥ 0.50x | PASS | median of 7 interleaved paired ratios; hd 571 MB/s (1088890 B document), Node 417 MB/s; HD work 491 ms over 270 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| text-throughput | regex find_all, hd / Node MB/s | 0.89x | ≥ 0.50x | PASS | median of 7 interleaved paired ratios; hd 118 MB/s (1088890 B document), Node 131 MB/s; HD work 485 ms over 55 repetitions, Node batches ≥500 ms; release build, run as hd FILE.cwasm |
| dead-code | Wasm bytes per 1,000 lines | 8429 B | ≤ 10240 B | PASS | 15949 B at 1075 lines, 91816 B at 10076 lines; release build, run as hd FILE.wasm |
| dead-code | no unused std in the program | none | none | PASS | 908 B either way; checked sizes, and import and export names |
| long-run-memory | RSS growth after warm-up, 1 min | 0.0 MB | ≤ 10.0 MB | PASS | 28598000 requests; RSS 26.1 MB after warm-up, 26.1 MB at the end; release build, run as hd FILE.cwasm |

## Correctness gate

| Metric | Target | Value | Goal | Status | Note |
| --- | --- | --- | --- | --- | --- |
| conformance | pass rate, known failures excluded | 100.0% | ≥ 100.0% | PASS | 10195 of 10195 unlisted cases passed |
| conformance | listed known failures | 0 | ≤ 0 | PASS | KNOWN_FAILURES.tsv |
| incremental-soundness | incremental equals clean, after each edit | 100.0% | ≥ 100.0% | PASS | 20 of 20 runs matched over 16 edits |

## Recent runs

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
