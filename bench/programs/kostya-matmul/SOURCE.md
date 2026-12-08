# Kostya matrix multiplication

Pinned upstream: [kostya/benchmarks](https://github.com/kostya/benchmarks/tree/83852b246c4f6342ba676d3f2eabc21c3089ef18), MIT; the licence is copied as `LICENSE`.

The unchanged reference sources are copied in `upstream/`:

- `matmul/matmul.js` -> `upstream/main.js`
- `matmul/matmul.rs/src/main.rs` -> `upstream/main.rs`
- `matmul/go/matmul/matmul.go` -> `upstream/main.go`

The executable reference adapters preserve matrix generation, transposition,
and ijk accumulation. They omit TCP benchmark notifications and replace the
Go utility driver with the same published calc(101) verification. They print
the result with six decimal places in every language to remove default float
formatting differences. The hd port follows the same algorithm using nested
value lists and explicit read loans. All versions round the dimension down to
the nearest even integer, exactly as upstream. They allocate four square
matrices, perform O(n^3) arithmetic, use O(n^2) space, and recurse nowhere.

Input is the dimension from argv (default 100; benchmark inputs are at least 2).
Output is the centre element of A*B, followed by a newline. The upstream
calc(101) verification is included before the measured calculation.

The hd entry uses documented compile-time input constants matching cases.toml reference arguments, as the existing catalogue does. The quick tier selects cases without changing inputs. Executable references retain their argv adapters.
