# Console

Status: standard library specification draft.

This chapter defines the part of `std.console` that `lib/std` writes in
ordinary hd over the language tier:

- `print`, which writes text without adding a newline;
- `eprintln`, which writes a line to standard error;
- when the host's console output becomes visible;
- the host capability trait `ConsoleInput`, and the helpers `read_line!` and `read_all!`;
- `ConsoleStream`, and the traits and display text of `ConsoleError`;
- the test providers `MemoryConsole` and `ScriptedInput`.

The language tier keeps what the prelude and the conformance harness name
([Console](../lang/10-modules.md#console)):

| Item | Why it stays in the language tier |
| --- | --- |
| `Console`, `ConsoleError` | prelude names, and `Console` is in every default profile ([`module.profile.default`](../lang/10-modules.md#r-module.profile.default)) |
| `println` | a prelude function that the conformance harness uses |

## Printing Without A Newline

`print` writes Display text without adding a newline:

```text complete std/console/printing-without-a-newline/console-raw-writes.hd
use std.console.print

pub fn main() -> void $ Console:
    print("ready: ")
    println(1)
```

1. r[std-console.print.decl] `std.console` declares `pub fn print[T < Display](value: T) -> void $ Console`.
2. r[std-console.print.one-write-sync] `print(value)` calls the covering provider's `write_sync` once with `value.to_string()`, adding nothing.
3. r[std-console.print.error] If the write returns `.Err`, `print` panics. Panic: `explicit-panic`.
4. r[std-console.print.row] Each call requires a `Console` requirement row or a lexical provider scope. Error: `missing-requirement`.

## Standard Error

`eprintln` writes a line to standard error, as `println` writes one to
standard output:

```text complete std/console/standard-error/eprintln-error-line.hd
use std.console.eprintln

fn warn(message: string) -> void $ Console:
    eprintln("warning: ${message}")
```

1. r[std-console.eprintln.decl] `std.console` declares `pub fn eprintln[T < Display](value: T) -> void $ Console`. Code imports it, as in `use std.console.eprintln`.
2. r[std-console.eprintln.one-write-sync] `eprintln(value)` calls the covering provider's `write_error_sync` once with `value.to_string()` followed by `"\n"`.
3. r[std-console.eprintln.error] If the write returns `.Err`, `eprintln` panics. Panic: `explicit-panic`.
4. r[std-console.eprintln.row] Each `eprintln` call must be covered by a `Console` requirement row or a lexical provider scope. Error: `missing-requirement`.

5. r[std-console.eprint.decl] `std.console` declares `pub fn eprint[T < Display](value: T) -> void $ Console`.
6. r[std-console.eprint.one-write] `eprint(value)` calls the covering provider's `write_error_sync` once with `value.to_string()`, including empty text, and adds no newline.
7. r[std-console.eprint.error] A failed write makes `eprint` panic, as `eprintln` does. Panic: `explicit-panic`.
8. r[std-console.eprint.requirement] `eprint` requires a covering `Console` provider and never suspends. Error: `missing-requirement`.

```text mixed std/console/standard-error/eprintln-without-console.hd
use std.console.eprintln

pub fn main() -> void:
    eprintln("no console")  # error: missing-requirement
```

> **Why.** Standard error is a second stream of the same console, so it
> is a second method of `Console`, not a second trait. A program that
> prints needs one requirement for both streams.

## Host Output

The host's `Console` provider writes each line out before the write
returns, so before the program next waits on the host:

```hd complete
use std.console.eprintln
use std.time.{Clock, s, sleep}

fn main!() -> void $ Console + Clock:
    println("working")   # visible before the sleep starts
    sleep!(2s)
    eprintln("done")     # after "working", on standard error
```

1. r[std-console.host.visible-text-sync] Each `write_sync` or `write_error_sync` of the host's `Console` provider reaches its host stream before it returns.
2. r[std-console.host.chunk-order] The host's `Console` provider keeps standard output and standard error in their relative order: their chunks reach the host in call order.
3. r[std-console.host.coded-error] A closed or disconnected output stream returns `.Err(ConsoleError.Closed)`. Another host write failure returns `.Err(ConsoleError.Other(code))` with the signed host error code.

> **Note.** So a `println` or `eprintln` line is visible before the next
> host wait, such as a `sleep!` or a `send!`. A full stream blocks the
> write until the reader takes the text, as in Go and Rust.

> **Why.** A program that prints progress and then waits on a slow
> request shows the progress first.

## Console Input

`ConsoleInput` reads standard input one line at a time:

```text type-fragment
pub trait ConsoleInput:
    fn read_line!(&mut self) -> Result[string?, ConsoleError]
```

1. r[std-console.input.decl] `std.console` declares the host capability trait `ConsoleInput` with the method above. Code imports it, as in `use std.console.ConsoleInput`.
2. r[std-console.input.read-line] `read_line!` returns the next line of input without its line ending, or `.None` at the end of input.
3. r[std-console.input.line-ending-lf-crlf] The removed ending is one LF and its immediately preceding CR, if present; a lone CR remains in the returned text.
4. r[std-console.input.suspends] Console input is I/O, so `read_line!` is a bang call.
5. r[std-console.input.mut-ref.reference-values] `read_line!` takes `&mut self`, so `ConsoleInput` is a [mutable requirement trait](../lang/11-requirements-and-suspension.md#r-req.mut.trait-changing), `$.use(ConsoleInput)` is a `&mut dyn ConsoleInput` by [`req.ref.use.reference-values`](../lang/11-requirements-and-suspension.md#r-req.ref.use.reference-values), and a provider may advance through its input.
6. r[std-console.input.helper] `std.console` declares `pub fn read_line!() -> Result[string?, ConsoleError] $ ConsoleInput`, which calls `read_line!` on the `ConsoleInput` provider that covers the call.

```text complete std/console/console-input/console-input-helper.hd
use std.console.{ConsoleInput, read_line}

fn first_line!() -> string $ ConsoleInput:
    match read_line!():
        .Ok(.Some(line)) => line
        _ => ""
```

`read_all!` reads the rest of the input in one call, for a filter such as
`cat orders.json | total`:

```text complete std/console/console-input/console-read-all.hd
use std.console.{ConsoleInput, read_all}

fn whole_input!() -> string $ ConsoleInput:
    match read_all!():
        .Ok(text) => text
        .Err(_) => ""
```

7. r[std-console.input.read-all-preserves-text] `ConsoleInput` declares `fn read_all!(&mut self) -> Result[string, ConsoleError]`, returning the remaining input without newline translation.
8. r[std-console.input.read-all-end] It returns `""` when no input remains, after which `read_line!` returns `.Ok(.None)`.
9. r[std-console.input.read-all-default] `read_all!` has a default body, so a provider need not define it. The body calls `read_line!` until it returns `.Ok(.None)`, appends each line and a `\n` to one `StringBuilder`, and returns the first `.Err` that `read_line!` returns. Since `read_line!` drops each line ending, the body cannot tell whether the last line had one: it approximates by ending every line with `\n`.
10. r[std-console.input.read-all-host-preserves-bytes] The host's `ConsoleInput` provider overrides `read_all!` to preserve all remaining standard-input bytes, including CRLF and lone CR, except malformed UTF-8.
11. r[std-console.input.read-all-host-lossy] Malformed UTF-8 is replaced as [`string::from_utf8_lossy`](text.md#r-std-text.utf8.from-utf8-lossy) specifies.
12. r[std-console.input.read-all-host-read-error] A host read failure returns `.Err(ConsoleError.Other(code))` with the signed host error code.
13. r[std-console.input.read-all-helper] `std.console` declares `pub fn read_all!() -> Result[string, ConsoleError] $ ConsoleInput`, which calls `read_all!` on the `ConsoleInput` provider that covers the call. A typed read is `decode::[T](read_all!()?)`.

> **Why.** Input is its own trait, apart from `Console`, so a program
> that only prints gains no authority to read.

## Standard Input Bytes

`stdin()` reads standard input as bytes, a chunk at a time, as they
arrive:

```text complete
use std.console.{ConsoleInput, stdin}
use std.io.Read

fn first_chunk!() -> List[u8] $ ConsoleInput:
    let mut input = stdin()
    input.read!(4096).unwrap_or([])
```

```text type-fragment
pub trait StdinHandle < Read

pub struct Stdin:
    handle: *mut dyn StdinHandle

pub fn stdin() -> Stdin $ ConsoleInput
```

1. r[std-console.stdin.decl] `std.console` declares `Stdin`, with private fields, which implements [`Read`](io.md#reading-in-chunks), and `pub fn stdin() -> Stdin $ ConsoleInput`, which returns the covering provider's `stdin()`. Code imports them, as in `use std.console.{Stdin, stdin}`.
2. r[std-console.stdin.handle] `ConsoleInput` declares `fn stdin(&mut self) -> *mut dyn StdinHandle`, and `std.console` declares the handle trait `StdinHandle < Read`. A provider defines `stdin`; it has no default body.
3. r[std-console.stdin.exact] A host `Stdin` returns the input's bytes exactly as read: a `\r\n` stays two bytes, and bytes that are not UTF-8 stay as they are.
4. r[std-console.stdin.chunks] Each `read!(max)` of the host's `Stdin` is one host call. It returns the bytes that have arrived, at most `max`, as soon as there is one, and an empty list at the end of input.
5. r[std-console.stdin.shared] The host's `Stdin`, `read_line!`, and `read_all!` read one buffered input, so each byte goes to exactly one of them, in the order the calls ask.
6. r[std-console.stdin.not-disposable] A `Stdin` is not a closable handle. Standard input belongs to the process, so nothing disposes it. Every `stdin()` reads the same input.

> **Why.** A line read decodes text and drops line endings. A filter that
> copies its input, or a decoder that frames values its own way, needs
> the bytes as they are. A file is disposed where its scope ends
> ([Reading Files In Chunks](fs.md#reading-files-in-chunks)); standard input
> is not, as Rust's `Stdin` has no `close`.

## Console Errors

`ConsoleError` is a prelude enum with closed, denied, and other failures:

```text complete std/console/console-errors/console-error-traits.hd
fn closed(error: ConsoleError) -> bool:
    error == ConsoleError.Closed
```

1. r[std-console.error.traits] `ConsoleError` implements `Eq`, `Debug`, and `Display`. Its `Display` text for `Closed` is `console closed`.
2. r[std-console.error.debug-coded-payloads] Its `Debug` writes the qualified variant name and named payloads, including `ConsoleError.NotGranted(stream=ConsoleStream.Stdout)` and `ConsoleError.Other(code=1)`.
3. r[std-console.error.coded-display] `NotGranted(stream)` displays `console access to STREAM is not granted`, where the stream text is `stdout`, `stderr`, or `stdin`; `Other(code)` displays `console error CODE`.
4. r[std-console.error.payload-equality] Equality compares the variant and its payload.
5. r[std-console.error.error] `ConsoleError` implements `std.error.Error`, as [Standard Error Types](error.md#standard-error-types) requires.

## Buffer Console

`MemoryConsole` is the recording `Console` provider for tests:

```text complete std/console/buffer-console/buffer-console.hd
use std.console.MemoryConsole
fn greet(name: string) -> void $ Console:
    println("hello, ${name}")

tests:
    use std.testing.assert_equal

    it("records the line"):
        console := MemoryConsole::new()
        $.with(Console=console):
            greet("Ada")
        assert_equal(console.output(), ["hello, Ada", "\n"], reason="text and newline writes")
```

1. r[std-console.buffer.recording-provider] `std.console` declares `MemoryConsole`, which implements `Console` and `Debug`, with private recording fields. Code imports it, as in `use std.console.MemoryConsole`.
2. r[std-console.buffer.install-ref] `MemoryConsole::new() -> *mut MemoryConsole` returns a new object holding a console that has recorded nothing. `MemoryConsole` is a struct used behind that reference, and it implements `Console`'s `&mut self` methods. So installing it as `Console=console` shares the object, by [`req.ref.install-counted`](../lang/11-requirements-and-suspension.md#r-req.ref.install-counted), and the code that installed it reads what was written.
3. r[std-console.buffer.output-text-sync] `c.output() -> List[string]` returns each `write_sync` text unchanged, in call order, including any newline supplied by the caller.
4. r[std-console.buffer.error-text-sync] `c.error_output() -> List[string]` returns each `write_error_sync` text unchanged, in call order, including any newline supplied by the caller. `MemoryConsole` overrides `write_error_sync`, so error lines are not in `output()`.
5. r[std-console.buffer.never-fails] Every write returns `.Ok(())`.

> **Why.** A test checks what a program printed and what it reported
> apart, as Go's `bytes.Buffer` pair for `Stdout` and `Stderr` lets it.

## Scripted Input

`ScriptedInput` is the deterministic `ConsoleInput` provider:

```text complete std/console/scripted-input/scripted-input.hd
use std.console.{ConsoleInput, ScriptedInput, read_line}
fn first_line!() -> string $ ConsoleInput:
    match read_line!():
        .Ok(.Some(line)) => line
        _ => ""

tests:
    use std.testing.assert

    it("reads the scripted line"):
        input := ScriptedInput::new(["yes"])
        $.with(ConsoleInput=input):
            assert(first_line!() == "yes", reason="the first line")
```

1. r[std-console.scripted.decl] `std.console` declares `ScriptedInput`, which implements `ConsoleInput` and `Debug`, with private fields. Code imports it, as in `use std.console.ScriptedInput`.
2. r[std-console.scripted.new-ref] `ScriptedInput::new(lines: List[string]) -> *mut ScriptedInput` returns a new object holding a provider that has read none of `lines`. Installing it shares the object, so later reads continue where earlier ones stopped.
3. r[std-console.scripted.read] Each `read_line!` returns `.Ok(.Some(line))` for the next unread line, in order.
4. r[std-console.scripted.end] Once every line is read, `read_line!` returns `.Ok(.None)`, on every later call too.
5. r[std-console.scripted.read-all] `ScriptedInput` overrides `read_all!`: it returns each unread line followed by `\n`, then has read every line. A scripted line has no ending of its own, so this is the text a host gives for input whose every line ends.
6. r[std-console.scripted.no-host] A `ScriptedInput` reads nothing from the host's standard input.
7. r[std-console.scripted.stdin] `ScriptedInput`'s `stdin` takes every unread line: its handle reads each line followed by `\n`, as UTF-8 bytes, and later reads of lines return `.Ok(.None)`.

> **Why.** Every host capability trait has a deterministic provider
> beside it, so a test never touches the host.

See also: [Console](../lang/10-modules.md#console),
[Host Capabilities](../cli/command-line.md#host-capabilities).

## Terminal streams

1. r[std-console.terminal.query] `pub fn is_terminal(stream: ConsoleStream) -> bool $ Console` calls the covering provider's `is_terminal(&self, stream: ConsoleStream) -> bool` method.
2. r[std-console.terminal.default] The default `Console.is_terminal` body returns `false`.
3. r[std-console.terminal.host] A host provider returns whether the named standard stream is a terminal; the browser returns `false`.
4. r[std-console.terminal.memory] `MemoryConsole` exposes `stdout_is_terminal`, `stderr_is_terminal`, and `stdin_is_terminal` as public `bool` fields, initially `false`, and answers from the named field.

> **Why.** Programs select colors for terminals and plain text for pipes;
> Rust's `std::io::IsTerminal` asks the same question without changing the device.

```hd complete
use std.console.{eprint, terminal_size}

fn progress_columns() -> Result[u16, ConsoleError] $ Console:
    eprint("working")
    size := terminal_size(.Stderr)?
    .Ok(size.map(fn(value): value.columns).unwrap_or(80))
```

5. r[std-console.terminal.size-type] `TerminalSize` is a value with public `columns: u16` and `rows: u16` fields, implementing `Eq` and `Debug`.
6. r[std-console.terminal.size] `terminal_size(stream: ConsoleStream) -> Result[TerminalSize?, ConsoleError] $ Console` calls the covering provider's `terminal_size(&self, stream)` method.
7. r[std-console.terminal.size-default] The default method returns `.Ok(.None)`, so existing custom consoles need no new method body.
8. r[std-console.terminal.size-host] A host queries the named stream's terminal dimensions without reading input, changing descriptor flags, or borrowing another stream's dimensions. The Node host answers best effort through Node's public TTY API, and may keep reporting the size of its first query after a resize.
9. r[std-console.terminal.size-absence] A host with a non-terminal stream or zero/unavailable dimensions returns `.Ok(.None)`; the browser has no terminal dimensions.
10. r[std-console.terminal.size-error] A failed host query returns `ConsoleError.Other(code)` with its signed host error code; provider errors propagate unchanged.
11. r[std-console.terminal.size-grant] The host checks the existing boolean `Console` grant before the query; a refusal names the supplied stream in `NotGranted`.
12. r[std-console.terminal.size-sync] The query never suspends, changes terminal mode, or creates a resize subscription or user-owned resource.
13. r[std-console.terminal.size-memory] `MemoryConsole` exposes independent public `stdout_size`, `stderr_size`, and `stdin_size` fields of type `TerminalSize?`, initially `.None`.
14. r[std-console.terminal.size-memory-answer] Its method returns the selected field in `.Ok`, without accessing the host.
15. r[std-console.terminal.size-cost] A size query has constant cost and retains no per-query resource; unused operations perform no query.

## Standard Output Bytes

The byte writers share the covering console’s streams with text printing.

```hd complete
use std.io.{stdout, Write}

pub fn main!() -> void $ Console:
    stdout().write!([255u8, 0u8]).expect("raw bytes")
```

1. r[std-console.output.handle] `Console` requires `fn stdout(&mut self) -> *mut dyn Write` and `fn stderr(&mut self) -> *mut dyn Write`, with `Write` from `std.io`.
2. r[std-console.output.raw] A host writer preserves every byte passed to `write!`, including NUL and malformed UTF-8.
3. r[std-console.output.order] Byte writes, flushes, and text writes to the host console reach their streams in call order.
4. r[std-console.output.flush] `flush!` completes pending output and returns any output failure as an `IoError`.
5. r[std-console.output.errors] Host byte writers report closed streams as `IoError.Closed` and denied access as `IoError.NotGranted`, naming the stream.
6. r[std-console.output.not-disposable] Output writers do not close the process's standard streams and need no disposal.
7. r[std-console.buffer.byte-views] `MemoryConsole.output_bytes()` and `error_output_bytes()` return all bytes written to their respective streams, in write order.
8. r[std-console.buffer.byte-text] The byte views UTF-8 encode text writes and preserve byte writes without decoding.
9. r[std-console.buffer.raw-chunks] Each byte write adds one text chunk to `output()` or `error_output()`, decoded independently with `string::from_utf8_lossy`.
10. r[std-console.buffer.writer-shared] Writers returned by `MemoryConsole` share its recording state and remain usable after the provider scope ends.
11. r[std-console.buffer.byte-cost] Recording costs amortized O(chunks + bytes); constructing a byte view costs O(chunks + returned bytes).

> **Why.** Filters need unchanged bytes; text inspection remains convenient
> for tests. Rust's standard streams implement `Write` over the same streams
> used by printing.

## Custom Providers

A custom console supplies both text methods and byte writers. Generic
requirement and receiver examples can use local traits without importing
library I/O types.

1. r[std-console.provider.required-writers] Every custom `Console` implementation defines `stdout` and `stderr`; neither method has a default body.
2. r[std-console.provider.writer-errors] Helpers return the provider's writer unchanged, so its write and flush errors propagate unchanged.
3. r[std-console.println.error-category] When the covering provider's write fails, `println`'s panic is an ordinary `panic` call in `std`, so its category is `explicit-panic`. Panic: `explicit-panic`.

A recording provider receives each printed line in one text write:

```text complete std/console/custom-providers/println-recording-provider.hd
use std.io as console_io
struct MemoryConsole:
    lines: List[string]

impl Console for MemoryConsole:
    fn stdout(&mut self) -> *mut dyn console_io.Write:
        box(console_io.Cursor::new([]))

    fn stderr(&mut self) -> *mut dyn console_io.Write:
        box(console_io.Cursor::new([]))

    fn write_sync(&mut self, text: string) -> Result[void, ConsoleError]:
        self.lines.push(text)
        .Ok(())

    fn write_error_sync(&mut self, text: string) -> Result[void, ConsoleError]:
        self.write_sync(text)

fn greet(name: string) -> void $ Console:
    println("hello, ${name}")

pub fn main() -> void $ Console:
    console := box(MemoryConsole { lines: [] })
    $.with(Console=console):
        greet("Ada")
    println("recorded: ${console.lines[0]}")
```
