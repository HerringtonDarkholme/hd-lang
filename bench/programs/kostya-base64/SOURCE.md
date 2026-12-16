# Kostya Base64

Pinned upstream: [kostya/benchmarks](https://github.com/kostya/benchmarks/tree/83852b246c4f6342ba676d3f2eabc21c3089ef18), MIT; see LICENSE.
The untouched JS, Rust and Go sources are preserved in upstream/.

The executable adapters retain the hello/world fixtures, all-a input,
initial encode/decode, and separate encode/decode loops that sum result
lengths. They accept byte length and repetition count from argv, omit TCP
notifications and clock measurements, and print only the two accumulated
lengths. Go's published utility wrapper is inlined; the actual codec remains
encoding/base64.StdEncoding. JS keeps Buffer's codec; Rust keeps base64 0.22.1.
The hd port calls std.encoding.base64.Base64.Standard in the same pattern.
The codec implementations intentionally differ across languages, exactly as
they do upstream. Work is O(bytes*repetitions), live space O(bytes).

The adapted Rust manifest isolates this standalone benchmark from the repository workspace and retains the published release profile (LTO, one codegen unit, aborting panics and stripped symbols). The original manifest and lockfile remain untouched under upstream/.

The hd entry reads size and iteration count from argv at run time, as the Rust and Go entries do (defaults 131072 and 8192). The harness passes the selected catalog arguments; encoding and decoding algorithms are unchanged.

`main.mbt`: our port of `main.rs` on MoonBit's `moonbitlang/core/encoding/base64`.
