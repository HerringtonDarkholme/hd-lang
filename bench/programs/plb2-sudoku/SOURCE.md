# PLB2 Sudoku

Source: [attractivechaos/plb2](https://github.com/attractivechaos/plb2), commit
`1181b3b83fea52ee85a66548845f8bf92e33fb67` (2025-01-30), CC0-1.0.
The full upstream license is retained in `LICENSE` and `upstream/LICENSE`.

| File | Source |
| --- | --- |
| `upstream/sudoku.js` | `src/javascript/sudoku.js`, unchanged |
| `upstream/sudoku.rs` | `src/rust/sudoku.rs`, unchanged |
| `upstream/sudoku.go` | `src/go/sudoku.go`, unchanged |
| `main.js` | Same JavaScript solver class and hard20 table, unchanged; thin fixed-input checksum wrapper |
| `main.rs` | Same Rust solver; `solve` accepts a checksum sink and replaces its solution `println!` with that sink |
| `main.go` | Same Go solver; `sd_solve` accepts a checksum sink and replaces its solution `fmt.Println` with that sink |
| `main.hd` | Authored translation of the published JavaScript exact-cover solver, same candidate selection, update/revert loops and iterative backtracking |

The native wrapper main functions use the same twenty upstream puzzle strings.
Each language solves them in original order for twelve rounds (240 solutions).
No language receives a reduced input. Every solution contributes all 81 ASCII
digits, in order, to a single wrapping u32 FNV-1a checksum (offset 2166136261,
multiplier 16777619). Stdout is `solution-count checksum` plus a newline.
All wrappers assert the expected total solution count.
The supplied programs accept no workload arguments.

The algorithm constructs the same 729 candidate rows, each covering four of
324 constraints, and the inverse matrix with nine rows per constraint.
The hd port follows `main.rs` for the two contiguous u16 tables. Each
`List[u16]` holds one matrix in row-major order. Candidate `r` covers
`columns[r * 4 + k]` for `k` from 0 through 3. Constraint `c` has candidates
`rows[c * 9 + k]` for `k` from 0 through 8. The largest stored indices are
323 and 728 respectively. The hd port keeps the JavaScript solver's search
order and uses byte counters like Rust. Each row conflict count fits in
0..=4 because the selected rows cover disjoint constraints. hd uses u8
where Rust uses i8 for that nonnegative count. Both use u8 for column
availability (0 through 9 with bit 7 marking a covered constraint).
Go and Rust retain their published native integer widths and fixed arrays.
The solve loop is iterative; its explicit search depth is at most 81 minus
puzzle hints. Search work depends on the published puzzles, while storage is
bounded by these fixed matrices and stack arrays. This is constraint solving,
not an alternate implementation of the graph search or numeric kernels.

## Upstream byte identities

| File | SHA-256 |
| --- | --- |
| `upstream/sudoku.js` | `56fc4c90de96164244a4e87967f80690da427d49092da4e508d25151ec920102` |
| `upstream/sudoku.rs` | `ca77678e1d5636d76a0a28e8c91ae94af914fa52dada6b03c2221c1d11776d0f` |
| `upstream/sudoku.go` | `b3f1a7aa34e478a18a4cb850acffece090664cc71e17ddf77d5fc89b40a9f7bb` |
| `upstream/LICENSE` | `a2010f343487d3f7618affe54f789f5487602331c0a8d03f49e9a7c547cf0499` |

## Validation

All four ports emit `240 4036932181` plus a newline. The expected checksum was
computed independently from the unchanged upstream JavaScript program's complete
solutions at one round, then repeated twelve times through the common checksum.
HD type checking and lint passed with zero errors/warnings; release Wasmtime execution matched.
Rust `rustc --edition=2021 -O` and Go `go build -p 2` controls matched.
The JavaScript solver class and twenty-puzzle literal are byte-identical to
upstream. Rust and Go solver bodies match their upstream sources after reversing
only the documented checksum parameter/output substitution and formatting both.
Temporary native binaries were removed after validation.

`main.mbt`: our port of `main.rs`, with flat tables (`r[c * 9 + k]`, `c[r * 4 + k]`) and u8 counts wrapped at 256.
