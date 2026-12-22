# Module `std.console`

Print text, read from standard input, and test programs that do both.

Use `std.console.println` to show a result and `std.console.eprintln` for errors and
diagnostics, so output can be piped while messages still reach the person.
Use `read_line!` to read input one line at a time and `read_all!` for
the rest. For raw bytes, `std.console.stdin` gives a `std.io.Read` source. A program that
prints declares `$ Console`, and one that reads declares `$ ConsoleInput`.

Most programs need only `std.console.println` and `read_line!`. A program run by
`hd` gets the real terminal. In a test, install `std.console.MemoryConsole` to capture
what was printed and `std.console.ScriptedInput` to supply input lines, so the test
needs no terminal.

## Examples

```hd
use std.console.{Console, ConsoleInput, MemoryConsole, ScriptedInput, println, read_line}

fn greet!() -> void $ Console + ConsoleInput:
    println("Name?")
    name := read_line!().unwrap().unwrap_or("stranger")
    println("Hello, $name")

console := MemoryConsole::new()
input := ScriptedInput::new(["Ada"])
$.with(Console=console, ConsoleInput=input):
    greet!()
assert_equal(console.output(), ["Name?\n", "Hello, Ada\n"])
```

## `MemoryConsole`

```hd
pub struct MemoryConsole:
    pub stdout_is_terminal: bool = false
    pub stderr_is_terminal: bool = false
    pub stdin_is_terminal: bool = false
    pub stdout_size: TerminalSize? = .None
    pub stderr_size: TerminalSize? = .None
    pub stdin_size: TerminalSize? = .None
    # private fields omitted
```

The test `std.console.Console`: it records everything written instead of showing it.

Install it with `$.with(Console=console)`, run the code, then check `std.console.MemoryConsole.output`
and `std.console.MemoryConsole.error_output`, which give the text in the order it was written, or
`std.console.MemoryConsole.output_bytes` for the raw bytes. Set `stdout_is_terminal` and the size
fields to test code that formats differently on a terminal.

### Examples

```hd
use std.console.{Console, MemoryConsole, eprintln, println}

fn run!() -> void $ Console:
    println("result")
    eprintln("warning")

console := MemoryConsole::new()
$.with(Console=console):
    run!()
assert_equal(console.output(), ["result\n"])
assert_equal(console.error_output(), ["warning\n"])
```

### `MemoryConsole.new`

```hd
pub fn new() -> *mut MemoryConsole
```

Returns a recording console with nothing written yet.

#### Examples

```hd
use std.console.MemoryConsole

console := MemoryConsole::new()
assert(console.output().is_empty())
```

### `MemoryConsole.output`

```hd
pub fn output(&self) -> List[string]
```

Returns the standard output text chunks in order.

Each write adds one chunk, so `println("a")` adds `"a\n"`. A raw byte
write is decoded leniently. Join the chunks to get one string.

#### Examples

```hd
use std.console.{Console, MemoryConsole, print, println}

console := MemoryConsole::new()
$.with(Console=console):
    print("a")
    println("b")
assert_equal(console.output().join(""), "ab\n")
```

### `MemoryConsole.error_output`

```hd
pub fn error_output(&self) -> List[string]
```

Returns the standard error text chunks in order.

#### Examples

```hd
use std.console.{Console, MemoryConsole, eprint}

console := MemoryConsole::new()
$.with(Console=console):
    eprint("oops")
assert_equal(console.error_output(), ["oops"])
```

### `MemoryConsole.output_bytes`

```hd
pub fn output_bytes(&self) -> List[u8]
```

Returns every standard output byte in write order, without decoding.

Use it to check output that is not valid text.

#### Examples

```hd
use std.console.{Console, MemoryConsole, print}

console := MemoryConsole::new()
$.with(Console=console):
    print("hi")
assert_equal(console.output_bytes(), [104, 105])
```

### `MemoryConsole.error_output_bytes`

```hd
pub fn error_output_bytes(&self) -> List[u8]
```

Returns every standard error byte in write order, without decoding.

#### Examples

```hd
use std.console.{Console, MemoryConsole, eprint}

console := MemoryConsole::new()
$.with(Console=console):
    eprint("e")
assert_equal(console.error_output_bytes(), [101])
```

- `impl Console for MemoryConsole`
- `impl Debug for MemoryConsole` (derived)

## `ScriptedInput`

```hd
pub struct ScriptedInput:
    # private fields omitted
```

The test `std.console.ConsoleInput`: it answers with the lines you give it, then the end
of input.

Install it with `$.with(ConsoleInput=input)`. Each `read_line!` takes the
next line; after the last one it returns `.None`. `read_all!` joins the
remaining lines, each ended with a newline.

### Examples

```hd
use std.console.{ConsoleInput, ScriptedInput, read_line}

input := ScriptedInput::new(["x"])
$.with(ConsoleInput=input):
    assert_equal(read_line!().unwrap(), .Some("x"))
    assert_equal(read_line!().unwrap(), .None)
```

### `ScriptedInput.new`

```hd
pub fn new(lines: List[string]) -> *mut ScriptedInput
```

Returns an input that answers `lines` in order, then the end of input.

#### Examples

```hd
use std.console.{ConsoleInput, ScriptedInput, read_all}

input := ScriptedInput::new(["a", "b"])
$.with(ConsoleInput=input):
    assert_equal(read_all!().unwrap(), "a\nb\n")
```

- `impl ConsoleInput for ScriptedInput`
- `impl Debug for ScriptedInput` (derived)

## `TerminalSize`

```hd
pub struct TerminalSize:
    pub columns: u16
    pub rows: u16
```

The size of a terminal in character cells.

### Examples

```hd
use std.console.TerminalSize

size := TerminalSize { columns: 80, rows: 24 }
assert_equal(size.columns, 80)
```

- `impl Debug for TerminalSize` (derived)
- `impl Eq for TerminalSize` (derived)

## `Stdin`

```hd
pub struct Stdin:
    # private fields omitted
```

Standard input as a `std.io.Read` source of its exact bytes.

Get it from `std.console.stdin`. Use it when input is binary or must be read in chunks
rather than lines.

### Examples

```hd
use std.console.{ConsoleInput, ScriptedInput, stdin}
use std.io.Read

input := ScriptedInput::new(["abc"])
$.with(ConsoleInput=input):
    let mut source = stdin()
    assert_equal(source.read!(2).unwrap(), [97, 98])
```

- `impl Read for Stdin`

## `ConsoleStream`

```hd
pub enum ConsoleStream:
    Stdout
    Stderr
    Stdin
```

Names one of the three standard streams: output, error or input.

Pass one to `std.console.is_terminal` or `std.console.terminal_size`.

### Examples

```hd
use std.console.ConsoleStream

assert(ConsoleStream.Stdout != ConsoleStream.Stderr)
```

- `impl Display for ConsoleStream`
- `impl Debug for ConsoleStream` (derived)
- `impl Eq for ConsoleStream` (derived)

## `ConsoleError`

```hd
@error
pub enum ConsoleError:
    @error("console closed")
    Closed
    @error("console access to ${stream} is not granted")
    NotGranted(stream: ConsoleStream)
    @error("console error ${code}")
    Other(code: i32)
```

Why a console call failed.

`Closed` means the stream was closed, such as a broken pipe. `NotGranted`
names the stream the program may not use. `Other` carries a code from the
host.


- `impl Display for ConsoleError`
- `impl Error for ConsoleError`
- `impl Debug for ConsoleError` (derived)
- `impl Eq for ConsoleError` (derived)

## `Console`

```hd
pub trait Console:
    fn stdout(&mut self) -> *mut dyn Write
    fn stderr(&mut self) -> *mut dyn Write
    fn is_terminal(&self, stream: ConsoleStream) -> bool
    fn write_sync(&mut self, text: string) -> Result[void, ConsoleError]
    fn write_error_sync(&mut self, text: string) -> Result[void, ConsoleError]
    fn terminal_size(&self, stream: ConsoleStream) -> Result[TerminalSize?, ConsoleError]
```

The capability to write standard output and standard error.

A function that prints declares `$ Console`. Most code calls `std.console.println` and
its relatives, which use the installed provider. Implement the trait only to
provide a different destination for output, such as a log window.

### Examples

```hd
use std.console.{Console, MemoryConsole, println}

fn banner!() -> void $ Console:
    println("== report ==")

console := MemoryConsole::new()
$.with(Console=console):
    banner!()
assert_equal(console.output(), ["== report ==\n"])
```

### `Console.stdout`

```hd
fn stdout(&mut self) -> *mut dyn Write
```

The provider's byte writer for standard output.

### `Console.stderr`

```hd
fn stderr(&mut self) -> *mut dyn Write
```

The provider's byte writer for standard error.

### `Console.is_terminal`

```hd
fn is_terminal(&self, stream: ConsoleStream) -> bool
```

Whether this stream is a terminal; custom providers default to false.

### `Console.terminal_size`

```hd
fn terminal_size(&self, stream: ConsoleStream) -> Result[TerminalSize?, ConsoleError]
```

The requested stream's dimensions, when available.

## `ConsoleInput`

```hd
pub trait ConsoleInput:
    fn read_line!(&mut self) -> Result[string?, ConsoleError]
    fn read_all!(&mut self) -> Result[string, ConsoleError]
    fn stdin(&mut self) -> *mut dyn StdinHandle
```

The capability to read standard input.

A function that reads declares `$ ConsoleInput`. Most code calls
`read_line!` and `read_all!`. `read_line!` returns one line at a time
and `.None` at the end of input, and `read_all!` returns the rest of the
text. Implement the trait only to provide a different source of input.

### Examples

```hd
use std.console.{ConsoleInput, ScriptedInput, read_line}

fn first_line!() -> string? $ ConsoleInput:
    read_line!().unwrap()

input := ScriptedInput::new(["one", "two"])
$.with(ConsoleInput=input):
    assert_equal(first_line!(), .Some("one"))
```

## `StdinHandle`

```hd
pub trait StdinHandle < Read
```

A source of standard input bytes that a console provider returns from `std.console.stdin`.

You do not name it. Use `std.console.stdin`, which wraps it as a `std.console.Stdin`.


## `read_line`

```hd
pub fn read_line!() -> Result[string?, ConsoleError] $ ConsoleInput
```

Reads the next line of input, without its line ending.

Returns `.None` at the end of input, so a loop can stop on it. An empty line
is `.Some("")`, not the end. The call waits for input and suspends only this
task.

### Errors

Returns a `std.console.ConsoleError` when input is closed or not granted.

### Examples

```hd
use std.console.{ConsoleInput, ScriptedInput, read_line}

fn count_lines!() -> usize $ ConsoleInput:
    let mut count = 0
    while true:
        match read_line!().unwrap():
            .Some(_) => count += 1
            .None => break
    count

input := ScriptedInput::new(["a", "", "b"])
$.with(ConsoleInput=input):
    assert_equal(count_lines!(), 3)
```

## `read_all`

```hd
pub fn read_all!() -> Result[string, ConsoleError] $ ConsoleInput
```

Reads all the remaining input as one string.

Use it for a filter that processes the whole input at once. For a very large
input, read line by line with `read_line!` instead.

### Errors

Returns a `std.console.ConsoleError` when input is closed or not granted.

### Examples

```hd
use std.console.{ConsoleInput, ScriptedInput, read_all}

fn word_count!() -> usize $ ConsoleInput:
    read_all!().unwrap().split_whitespace().count()

input := ScriptedInput::new(["a b", "c"])
$.with(ConsoleInput=input):
    assert_equal(word_count!(), 3)
```

## `println`

```hd
pub fn println[T < Display](value: T) -> void $ Console
```

Prints `value` as text, followed by a newline, to standard output.

Anything with `Display` works: strings, numbers, and your own types. Use
`std.console.eprintln` for messages that should not be mixed into piped output.

### Panics

Panics when the write fails, such as a closed pipe.

### Examples

```hd
use std.console.{Console, MemoryConsole, println}

fn report!(count: i32) -> void $ Console:
    println("found $count files")

console := MemoryConsole::new()
$.with(Console=console):
    report!(3)
assert_equal(console.output(), ["found 3 files\n"])
```

## `print`

```hd
pub fn print[T < Display](value: T) -> void $ Console
```

Prints `value` as text to standard output, with no newline.

Use it for a prompt or to build a line in pieces. Output may be buffered by
the terminal until a newline.

### Panics

Panics when the write fails.

### Examples

```hd
use std.console.{Console, MemoryConsole, print}

fn prompt!() -> void $ Console:
    print("> ")

console := MemoryConsole::new()
$.with(Console=console):
    prompt!()
assert_equal(console.output(), ["> "])
```

## `eprintln`

```hd
pub fn eprintln[T < Display](value: T) -> void $ Console
```

Prints `value` and a newline to standard error.

Use it for diagnostics and errors, so they do not corrupt output that is
piped to another program.

### Panics

Panics when the write fails.

### Examples

```hd
use std.console.{Console, MemoryConsole, eprintln}

fn warn!(message: string) -> void $ Console:
    eprintln("warning: $message")

console := MemoryConsole::new()
$.with(Console=console):
    warn!("low disk")
assert_equal(console.error_output(), ["warning: low disk\n"])
```

## `eprint`

```hd
pub fn eprint[T < Display](value: T) -> void $ Console
```

Prints `value` to standard error, with no newline.

### Panics

Panics when the write fails.

### Examples

```hd
use std.console.{Console, MemoryConsole, eprint}

console := MemoryConsole::new()
$.with(Console=console):
    eprint("progress...")
assert_equal(console.error_output(), ["progress..."])
```

## `stdin`

```hd
pub fn stdin() -> Stdin $ ConsoleInput
```

Returns standard input as a `std.io.Read` source of its exact bytes.

Use it to copy or parse binary input. For text lines use `read_line!`.

### Examples

```hd
use std.console.{ConsoleInput, ScriptedInput, stdin}
use std.io.Read

input := ScriptedInput::new(["hi"])
$.with(ConsoleInput=input):
    let mut source = stdin()
    assert_equal(source.read!(8).unwrap().len() > 0, true)
```

## `is_terminal`

```hd
pub fn is_terminal(stream: ConsoleStream) -> bool $ Console
```

Tells whether `stream` is connected to a terminal.

Use it to turn color or progress bars on only when a person is watching.
Piped or redirected output is not a terminal.

### Examples

```hd
use std.console.{Console, ConsoleStream, MemoryConsole, is_terminal}

fn use_color!() -> bool $ Console:
    is_terminal(ConsoleStream.Stdout)

console := MemoryConsole::new()
console.stdout_is_terminal = true
$.with(Console=console):
    assert(use_color!())
```

## `terminal_size`

```hd
pub fn terminal_size(stream: ConsoleStream) -> Result[TerminalSize?, ConsoleError] $ Console
```

Returns the size of the terminal behind `stream`, or `.None` when it has
none.

Use it to wrap or truncate output to the screen width.

### Errors

Returns a `std.console.ConsoleError` when the stream cannot be queried.

### Examples

```hd
use std.console.{Console, ConsoleStream, MemoryConsole, TerminalSize, terminal_size}

fn width!() -> u16 $ Console:
    match terminal_size(ConsoleStream.Stdout).unwrap():
        .Some(size) => size.columns
        .None => 80

console := MemoryConsole::new()
console.stdout_size = .Some(TerminalSize { columns: 100, rows: 30 })
$.with(Console=console):
    assert_equal(width!(), 100)
```
