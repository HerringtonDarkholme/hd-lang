# Format Specs In Interpolation

Status: accepted by the owner, 2026-11-29, every question as recommended
(Owner Decisions below); domain: language (string interpolation: lexer,
parser and checker), plus private `std.format` helpers. It answers #2474 tier 2, design 2. Records under review:
[String Interpolation](../../spec/lang/05-expressions.md#string-interpolation),
[Interpolation](../../spec/lang/01-lexical-structure.md#interpolation),
[spec/std/format.md](../../spec/std/format.md),
[Padding](../../spec/std/text.md#r-std-text.pad.length) and
[Fixed-point text](../../spec/std/num.md#r-std-num.to-fixed.decl).

## Owner Decisions

Owner, 2026-11-29 (PR #2502), each as recommended:

1. **Grammar:** Rust's `[[fill]align][+][#][0][width][.precision][type]`
   plus Python's `,` grouping, with type letters `x X o b`.
2. **Runtime width and precision:** `${x:>$w.$p}`, each a `usize` identifier.
3. **Opting in:** no new trait. Fill, align and width pad any `Display`;
   numeric parts apply to built-in numbers only.
4. **Parsing:** the first `:` at bracket depth 0 ends the expression. An
   inline `if` inside `${}` needs parentheses.
5. **Scope:** compile time only. Debug is `${debug(x):<20}`, with no
   `${x:?}` and no runtime `format(value, spec)`.
6. **`.N` on a string** truncates to N characters, as in Rust, Python and C.
7. **Negative hex** prints the type's bit pattern, as Rust does.
8. **Precision limit:** 100, named as a spec limit with its own panic.

## The Proposal

A braced interpolation may end in a format spec after a colon, in Rust's
grammar: `${x:>8.2}`. The checker reads the spec against the value's type,
so a wrong option is a build error, not a run-time surprise. Padding works
on any `Display`; the number options work on the built-in numbers. A plain
`${x}`, and `$x`, lower exactly as today.

```text
fn report(name: string, width: usize, mean_ms: f64, bytes: u64) -> string:
    "${name:<$width} ${mean_ms:>8.2} ms ${bytes:>14,} B"  # hypothetical syntax
# report("parse_json", 16, 12.35, 1048576) is
# "parse_json          12.35 ms      1,048,576 B"
```

The lowering targets are the checked package [format-spec/](format-spec/)
(`src/format_spec.hd`); `src/examples.hd` shows what each spec'd string
in this doc lowers to.

## Open Questions

1. **The grammar.** Recommendation: Rust's
   `[[fill]align][+][#][0][width][.precision][type]`, plus Python's `,`
   grouping. Type letters `x`, `X`, `o`, `b` only: no `e`/`E` (a new host
   primitive), no `?` (`debug(x)` exists), no `_`, no `-` or space sign.

   ```text
   # id 42, count 12345, delta 3: "0x002a     12,345 +3"
   line := "${id:#06x} ${count:>10,} ${delta:+}"  # hypothetical syntax
   ```

2. **Width and precision from a value.** Recommendation: `$name`, hd's
   own interpolation sigil, one identifier, of type `usize` exactly (an
   `i32` is `type-mismatch`). Rejected: Rust's `name$` and Python's `{name}`.

   ```text
   let width: usize = 16
   let digits: usize = 2
   line := "${name:<$width} ${score:.$digits}"  # hypothetical syntax
   ```

3. **How a type opts in.** Recommendation: no new trait. Fill, align and
   width pad any `Display` text, done by the interpolation. Sign, `#`, `0`,
   `,`, precision and letters belong to the built-in numbers (precision also
   to `string`).

   ```text
   impl Display for Level:
       fn to_string(&self) -> string: "WARN"
   tag := "[${level:<5}]"  # "[WARN ]"; hypothetical syntax
   ```

4. **Checking.** Recommendation: the lexer ends the expression at the
   first `:` token at bracket depth 0 and scans the spec raw. The parser
   checks its grammar (`invalid-format-spec`); the checker checks it
   against the type (`format-spec-type`). An inline `if` in `${}` then
   needs parentheses (2 files today). `.2` on a string cuts it, as in Rust,
   Python and C; `.2` on an integer and `x` on a float are errors.

   ```text
   a := "${ratio:x}"  # error: format-spec-type; hypothetical syntax
   b := "${count:.2}"  # error: format-spec-type; hypothetical syntax
   c := "${(if ok: "y" else: "n"):>3}"  # hypothetical syntax
   ```

5. **Cost.** Recommendation: accept: `${x}` unchanged; a spec'd piece
   stays inside today's one-allocation measured string, at one to three
   helper calls more per piece ([Cost](#cost)).

   ```text
   a := "${n}"  # signed_width, value_signed: as today
   b := "${n:>8}"  # int_len, value_fill, value_int; hypothetical syntax
   ```

6. **Interaction.** Recommendation: compile time only. No `${x:?}`: write
   `${debug(x):<20}`. `@error` messages take specs; prefixed strings
   (`sql"..."`) reject them; derives and `DebugWriter` are unchanged. No
   `format(value, spec)` function: `$w` covers run-time widths.

   ```text
   @error("took ${ms:.1} ms")  # hypothetical syntax
   struct Slow:
       ms: f64
   ```

## Problems It Solves

| Program | Today | With the proposal |
| --- | --- | --- |
| A benchmark table (Go's `testing` `%-*s`, pprof's `%5.2f`) | `"${name.pad_end(w)} ${ms.to_fixed(2).pad_start(8)} ms"`: 8 strings, as `pad_start` makes 3 ([text.hd](../../lib/std/text.hd)) | `"${name:<$w} ${ms:>8.2} ms"`: 2 strings (the float text, the result) |
| A code point label (clap's `U+{:04X}`) | `"U+${c.to_u32().to_radix(16).upper().pad_start(4, '0')}"`: 6 strings and 2 lists | `"U+${c.to_u32():04X}"`: 1 string, digits written in place |
| An archive listing with grouped sizes (`f"{n:,}"`) | no grouping in std; a hand loop | `"${file:<46} ${size:>14,}"` |
| A log column (env_logger's `{level:<5}`) | `"[${level.to_string().pad_end(5)}]"` | `"[${level:<5}]"`, with `Level` unchanged |

Each right-hand form is in `src/examples.hd` as its lowering, which
`hd check` types.

## How It Works

**Grammar.** Inside `${...}`, the first `:` token at bracket depth 0 ends
the expression ([`lex.interp.scanning`](../../spec/lang/01-lexical-structure.md#r-lex.interp.scanning)
already finds the closing `}` by depth). A `::` is one token, so
`${T::name()}` is no spec. The lexer then scans raw text to the `}`, so
`#` is not a comment. `$name` interpolation never takes a spec, so
`"$host:$port"` stays text.

```ebnf
spec      = [[fill] align] ["+"] ["#"] ["0"] [width] [","] ["." precision] [letter]
fill      = any scalar but "{" or "}"
align     = "<" | "^" | ">"
width     = digits | "$" identifier
precision = digits | "$" identifier
letter    = "x" | "X" | "o" | "b"
```

**Checking**, at the use site and against the static type; a generic `T`
is checked against its bounds, never per instance:

| Option | Integers | `f32`, `f64` | `string` | other `Display` |
| --- | --- | --- | --- | --- |
| fill, align, width | yes; default `>` | yes; default `>` | yes; default `<` | yes; default `<` |
| `+`, `0`, `,` | yes (`,` in decimal only) | yes | error | error |
| `.precision` | error | digits after the point | cut to that many scalars | error |
| `#`, letter | yes; a negative value writes its bit pattern | error | error | error |

A width counts scalars, as [`std-text.pad.length`](../../spec/std/text.md#r-std-text.pad.length)
does, Rust and Python too. `$name` reads a binding of type `usize`; an
integer literal settles to `usize`. A literal precision above 100 is an
error, matching [`std-num.to-fixed.digits-max`](../../spec/std/num.md#r-std-num.to-fixed.digits-max);
a `$p` above 100 panics as `to_fixed` does. References format as their
referent ([`expr.interp.reference`](../../spec/lang/05-expressions.md#r-expr.interp.reference)).

**Lowering.** Today a value string measures every piece, allocates once,
then writes each piece at its offset
([`expr.interp.builder.sized`](../../spec/lang/05-expressions.md#r-expr.interp.builder.sized)).
A spec only changes how one piece is measured and written. The spec is a
constant: the checker passes its fields as literals, and nothing parses at
run time.

| Piece | Measure | Write |
| --- | --- | --- |
| `${n}` (today) | `signed_width` | `value_signed` |
| `${n:>8}`, `${n:+05}`, `${n:#x}`, `${n:,}` | `int_len` or `uint_len`, then pad `= width - len` | `value_fill`, `value_int` or `value_uint` |
| `${x:>8.2}` | `float_text` (one host call, as `${x}` makes today) | `value_fill`, `value_text` |
| `${s:<10}`, `${s:.10}` | `char_prefix` (a view), `text_chars` | `value_text`, `value_fill` |
| `${p:>10}` user type | `write` into a builder, as today, then `text_chars` | `value_text`, `value_fill` |

The builder form ([`expr.interp.builder.push`](../../spec/lang/05-expressions.md#r-expr.interp.builder.push))
uses the same measures and pushes instead. Each `$name` is read once, after
its piece's value and before the next piece
([`expr.interp.value-snapshot`](../../spec/lang/05-expressions.md#r-expr.interp.value-snapshot)).

Nothing in std is dropped or changed: `pad_start`, `pad_end`, `to_fixed`
and `to_radix` stay. `to_radix` keeps its `-5` for a negative value, while
`${n:x}` writes the bit pattern, as Rust does.

## Cost

| Component | Cost |
| --- | --- |
| Code added | lexer about 40 lines, parser about 80 (a `FormatSpec` node), checker about 250 (type table, lowering); std helpers about 200 lines of hd; spec about 20 rules in two chapters; 3 diagnostic codes |
| Code removed | none |
| Compile time | per spec'd piece: O(spec length) once; strings with no spec: one depth test per `:` token inside `${}` |
| Runtime, no spec | zero: the same TIR and Wasm as today (phase 1 pins a WAT baseline) |
| Runtime, per spec'd piece | integer: 1 measure, at most 2 fills, 1 write, no allocation; float: 1 host call, as today's `${x}`; string or `Display`: one extra scalar count over the piece's bytes |
| Runtime, `$w` | one local read |
| Wasm size | only helpers a program calls: about 150 bytes for `value_int`, 60 for `value_fill` (estimates) |
| Web compiler gzip | about +3 KB of the 2 MB cap (estimate) |

No per-run work scales with program state: each piece costs in its own
bytes.

## Appendix A. Stress Test

Real code first, rewritten; then edge cases. "Probe" means a run of
rustc 1.97.1, Python 3.14.7 or zig 0.17.1 on this machine.

| Case | What happens | What the design does |
| --- | --- | --- |
| Go [testing/benchmark.go:748](https://github.com/golang/go/blob/go1.27.3/src/testing/benchmark.go#L748): `fmt.Fprintf(w, "%-*s\t", s.maxLen, benchName)` | ports to `"${bench_name:<$max_len}\t"` | as proposed |
| pprof [measurement.go:175](https://github.com/golang/go/blob/go1.27.3/src/cmd/vendor/github.com/google/pprof/internal/measurement/measurement.go#L175): `fmt.Sprintf("%5.2f%%", ratio)` | `"${ratio:5.2}%"` | as proposed |
| Python [dis.py:518](https://github.com/python/cpython/blob/v3.14.7/Lib/dis.py#L518): `f"{lbl:>{label_width}}"` | `"${lbl:>$label_width}"` | as proposed |
| Python [zipfile/\_\_init\_\_.py:1632](https://github.com/python/cpython/blob/v3.14.7/Lib/zipfile/__init__.py#L1632): `"%-46s %s %12d"` | `"${name:<46} $date ${size:12}"` | numbers default to `>` |
| clap_builder 4.6.7 [textwrap/core.rs:102](https://docs.rs/crate/clap_builder/4.6.7/source/src/output/textwrap/core.rs): `"{:?} U+{:04X}"` | `"${debug(ch)} U+${ch.to_u32():04X}"` | `?` dropped (question 6) |
| clap_builder [help_template.rs:682](https://docs.rs/crate/clap_builder/4.6.7/source/src/output/help_template.rs): `"{:spaces$}", ""` (indent by n) | `"${"":$spaces}"` works | `" ".repeat(spaces)` reads better |
| env_logger 0.11.11 [fmt/mod.rs:477](https://docs.rs/crate/env_logger/0.11.11/source/src/fmt/mod.rs): `{level:<5}` | Rust pads only because [log 0.4.35's `Level`](https://docs.rs/crate/log/0.4.35/source/src/lib.rs) calls `f.pad` | hd pads any `Display` (question 3) |
| env_logger [humantime.rs:104](https://docs.rs/crate/env_logger/0.11.11/source/src/fmt/humantime.rs): `{ts:.3}`; jiff's `Timestamp` reads `.3` as fraction digits | `format-spec-type` | finding: write `ts.with_millis()`; a user hook is question 3 |
| clap_builder [macros.rs:572](https://docs.rs/crate/clap_builder/4.6.7/source/src/macros.rs): `{hint:#}` renders a style's reset code | `format-spec-type` | finding: a method, `hint.reset()` |
| Python [fractions.py:478](https://github.com/python/cpython/blob/v3.14.7/Lib/fractions.py#L478): `f"{n:{thousands_sep}}"`, a spec part from a value | not expressible: only width and precision take `$` | `if sep == ",": "${n:,}" else: "$n"` |
| Python [timeit.py:353](https://github.com/python/cpython/blob/v3.14.7/Lib/timeit.py#L353): `"%.*g"`, significant digits | no `g` letter | finding: `.$p` digits after the point; `g` can come later |
| `${if ok: "y" else: "n"}` (2 conformance files) | the `:` after `ok` starts a spec; `invalid-format-spec` | fix-it adds parentheses (question 4) |
| `${f(fn(x): x + 1):>4}` | the closure's `:` is inside `( )` | as proposed |
| `${x:::>8}`, a `:` fill | `::` lexes first; the third `:` starts the spec, and `x::` is a syntax error | a `:` fill is not expressible; Rust allows it |
| `${x:}>5}`, a `}` fill | the spec ends at `}` | excluded by the grammar; Rust allows it (probe) |
| `${x:}`, an empty spec | `invalid-format-spec` | one form: write `${x}` (Rust accepts `{x:}`) |
| `${n:.2}` on `i64` | `format-spec-type` | Rust ignores it, printing `5`; Python raises at run time (probes) |
| `${t:.2}` with `T < Display` | `format-spec-type` | Rust compiles it and lets the impl decide |
| `${x:>$w}`, `w: i32` | `type-mismatch`, fix `usize(w)` | as Rust (`expected &usize`, probe) |
| `${x:.$p}`, `p` is 200 | panics, from `to_fixed` | Rust prints 200 digits; a priced limit, from JS's `toFixed` |
| `${n:x}`, `n: i32` is -5 | `fffffffb` | Rust's bit pattern; Python writes `-5` (probes) |
| a NaN with `:08.2` | `00000NaN` | as Rust (probe) |
| `${2.25:.1}` | `2.2`, ties to even | as Rust and Python (probes) |
| `${"日本":>6}` | 4 fill scalars; 8 terminal columns wide | as Rust and Python; display width is a package (#2474) |
| `sql"... ${id:>4}"` | `format-spec-in-template` | the prefix function gets values, not text |
| `"$host:$port"` | text, as today | `$name` takes no spec |

## Appendix B. Prior Art

**Rust** `std::fmt` (probe): the spec is checked at compile time;
`format_args!` lowers to a byte template and an argument array that
`core::fmt::write` interprets at run time (nightly 1.99, `-Zunpretty=hir`).
Width and precision only pad a user type whose `Display` calls `f.pad`.

```rust
println!("[{x:>8.2}]");                  // [    3.14]
println!("[{x:>w$.p$}]");                // w, p: usize, else E0308
println!("[{:#010b}] [{:+08.2}]", 5, x); // [0b00000101] [+0003.14]
println!("[{:.2}] [{:.2}]", "hello", 5); // [he] [5]
println!("[{:>10}]", p);                 // [(1, 2)]: no padding without f.pad
// {x:x} on f64: E0277, `f64: LowerHex` is not satisfied
```

hd takes the grammar and compile-time checking; it rejects the run-time
interpreter and the per-impl padding. Source:
[std::fmt](https://doc.rust-lang.org/std/fmt/index.html).

**Python** format spec mini-language
([PEP 3101](https://peps.python.org/pep-3101/),
[PEP 498](https://peps.python.org/pep-0498/),
[PEP 701](https://peps.python.org/pep-0701/)), probed:

```python
f"{x:>8.2}"           # '     3.1': two significant digits
f"{x:>8.2f}"          # '    3.14'
f"{x:>{w}.{p}f}"      # nested fields, any expression
f"{1234567:,}"        # '1,234,567'
f"{5:.2}"             # ValueError at run time
f"{P():>10}"          # TypeError: unsupported format string passed to P.__format__
f"{lambda x: x}"      # SyntaxError: lambda needs parentheses
```

hd takes `,` and the first-colon rule that makes a lambda need parentheses; it rejects `.2` as
significant digits and run-time checks. Source:
[Format Specification Mini-Language](https://docs.python.org/3/library/string.html#format-specification-mini-language).

**Zig** `std.fmt` (0.17.1, probe): checked at comptime; a user type's
`format(self, writer)` ignores width.

```zig
std.debug.print("[{d:>8.2}] [{X:0>4}]\n", .{ x, 255 }); // [    3.14] [00FF]
std.debug.print("[{d:>[1]}]\n", .{ x, w });              // width from argument 1
std.debug.print("[{f:>10}]\n", .{p});                    // [(2)]: no padding
std.debug.print("[{d}]\n", .{"ab"});  // error: invalid format string 'd'
```

Source: [lib/std/Io/Writer.zig](https://github.com/ziglang/zig/blob/0.17.1/lib/std/Io/Writer.zig).

**C#** composite formatting (not probed: no dotnet here): alignment after
a comma, then a format string the type reads through `IFormattable`.

```csharp
$"{x,8:F2}"      // "    3.14"
$"{name,-20}|"   // left-aligned in 20
$"{n:N0}"        // "1,234,567", culture-aware
```

hd rejects type-defined format strings, which only run time can check.
Source: [Composite formatting](https://learn.microsoft.com/en-us/dotnet/standard/base-types/composite-formatting).

**Swift** `FormatStyle` (swiftc 6.4, probe): no spec in interpolation;
typed style values, locale-aware.

```swift
x.formatted(.number.precision(.fractionLength(2)))  // "3.14"
1234567.formatted()                                 // "1,234,567"
String(format: "%8.2f", x)                          // C's printf, unchecked
```

Source: [FormatStyle](https://developer.apple.com/documentation/foundation/formatstyle).

**Go** `fmt` (camp 2): printf verbs checked by `go vet`, not the compiler;
`%-*s` takes the width from an argument. Kotlin (`"%8.2f".format(x)`), JS
(`toFixed`, `padStart`) and MoonBit are alike. Source:
[fmt](https://pkg.go.dev/fmt).

## Appendix C. Alternatives Considered

- **No syntax, methods only** (Go, Kotlin, Swift, JS). Needs no language
  rule, but each `pad_start` or `to_fixed` makes its own strings: 8 for
  the benchmark row above, against 2. Real programs pad in 20 of 24
  (#2474 survey).
- **Python's grammar.** `.2` means significant digits unless `f` follows,
  and errors surface at run time. Rust's reading matches `to_fixed`.
- **C#'s `{x,8:F2}`.** A second separator, and format strings each type
  parses at run time.
- **Rust's per-letter traits** (`LowerHex`, `UpperHex`, `Octal`,
  `Binary`, `LowerExp`, `UpperExp`). Six traits, implemented by numbers
  only in practice; and `Display` would need `Formatter` state for width.
- **One `Format` trait taking a parsed spec** (Python's `__format__`).
  It can come later, additively, if user types need precision.
- **A run-time `format(value, "…")`.** Parses at run time and checks
  nothing; `$w` and `$p` cover the dynamic widths Rust also covers.
- **A spec-colon heuristic** (the last `:` whose tail parses as a spec)
  keeps `${if a: b else: c}` but reads `else:x` as hex. One reading wins.

## Appendix D. Today In hd

- `${x:>8.2}` is a syntax error: "expected the end of an interpolation
  expression, found ':'" (`hd check`, this build).
- `${x:#x}` is worse: `#` starts a comment, so the lexer reports an
  unclosed `(` and an unterminated `${...}`.
- The lowering is in [crates/hd_check/src/expr.rs](../../crates/hd_check/src/expr.rs) (`string_expr`,
  `prepare_interpolation_value`): integers and chars are measured and
  written in place; floats and `bool` use `to_string`; any other type
  `write`s into a fresh builder.
- `pad_start`/`pad_end` count scalars and default to a space
  ([`std-text.pad.fill-default`](../../spec/std/text.md#r-std-text.pad.fill-default)).
- `to_fixed` rounds ties to even and allows up to 100 digits;
  `to_radix(16)` is lowercase and writes `-5` for `-5`.
- No std function groups digits.

## Appendix E. Details

- **Capability, fake, errors, suspension, resources:** none. Errors are
  build diagnostics; the one run-time failure is `to_fixed`'s panic for a
  `$p` above 100.
- **Names:** Rust's grammar; `,` from Python; `$name` from hd's own
  interpolation.
- **Formatting:** `hd fmt` keeps a spec as written.
- **Typing:** use sites only; a spec never drives inference except that
  `$w` and `$p` expect `usize`.
- **Patterns, closures, modules:** no interaction; a closure in `${}` keeps
  its colon inside parentheses.
- **Derives:** none generated or changed; `@error` messages are ordinary
  strings ([`annot.error.message.string`](../../spec/lang/14-annotations.md#r-annot.error.message.string)).
- **Ownership and inliner:** a value is lent as today
  ([`expr.interp.display.ref`](../../spec/lang/05-expressions.md#r-expr.interp.display.ref));
  the helpers are small and take literal forms, so the inliner folds them.
- **Soundness:** `char_prefix` shares the string's bytes, as
  `string_prefix` does today; no new unsafe form.
- **Diagnostics:** `invalid-format-spec` (grammar, from the parser, with
  the parentheses fix-it), `format-spec-type` (checker, naming the option
  and the type), `format-spec-in-template`. All three are new codes.
- **Spec rules:** a Format Specs subsection in
  [Interpolation](../../spec/lang/01-lexical-structure.md#interpolation)
  (colon, raw scan) and in
  [String Interpolation](../../spec/lang/05-expressions.md#string-interpolation)
  (the type table, lowering, order); conformance per row of the table, in
  three modes.
- **Parse log:** every `text` block here fails to parse at its first spec,
  as expected, since the syntax is hypothetical; the grammar block is not
  hd. Parsing checks syntax only. The package
  ([format-spec/](format-spec/)) passes `hd check --tests` and
  `hd fmt --check`; run both in that folder.
- **Phases** (about an hour each, each with its test): (1) lexer split and
  a `FormatSpec` node, with a WAT baseline proving `${x}` unchanged;
  (2) grammar errors and the parentheses fix-it, migrating the 2 files;
  (3) integer pieces and helpers, with fixtures per flag; (4) floats and
  `,`; (5) strings, `Display` padding, `$name`; (6) builder form, prefixed
  strings, `@error`; (7) spec rules and conformance in three modes.
