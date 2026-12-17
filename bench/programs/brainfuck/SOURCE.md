# Kostya Brainfuck

Pinned upstream: [kostya/benchmarks](https://github.com/kostya/benchmarks/tree/83852b246c4f6342ba676d3f2eabc21c3089ef18), MIT; see LICENSE.
The unchanged references are copied in upstream/, and bench.b is copied byte-for-byte.

Adapters remove TCP notifications and force the published QUIET checksum path.
Go's utility is included in one file, with its interface renamed only to avoid
colliding with the concrete Printer type. All languages retain nested Loop
ASTs, recursive parsing and recursive execution. Every source command remains
one operation; there is no command squashing or bytecode/jump-table rewrite.
The hd port uses value lists for AST children and signed 32-bit cells as the
published Rust version does. Tape growth follows the published JS/Go version. `main.rs` indexes the tape with bounds checks where the published version uses `get_unchecked`, since no hd port skips them.

Input is the program file path in argv. Output is `Output checksum: N` and a
newline. The published Hello World verification runs before the requested input.
For pinned bench.b: 220 bytes, 185 commands, max loop nesting 8, therefore at most 9
simultaneous parser/interpreter frames, including the outer frame. Parsing is
O(source bytes), interpreter work proportional to executed commands plus loop
tests. No depth cap is introduced. The fixed benchmark dataset bounds recursion;
no backend or benchmark tool adds input-controlled native recursion.

The hd entry reads its program file from argv at run time, as the Rust and Go entries do. The harness passes the selected catalog arguments and grants read access only to the declared input file. The parser and interpreter algorithms are unchanged.

`main.mbt`: our port of `main.rs`: the same recursive parser and interpreter. MoonBit's core has no file reader, so `bench.b` (220 bytes) is embedded.
