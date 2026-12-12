# Module `std.console`

The console: `println`, `eprintln`, standard input, and a recording provider for tests.

- [`Console`](#Console): The host capability to write unchanged output text and error text.
- [`ConsoleInput`](#ConsoleInput): The host capability to read a line of input.
- [`read_line`](#read_line): Returns the next line of input without its line ending, or `.None` at the end of input.
- [`read_all`](#read_all): Returns all remaining input as text without newline translation.
- [`MemoryConsole`](#MemoryConsole): The recording `Console` provider: it keeps lossless bytes and text chunks for tests.
- [`println`](#println): Writes `value`'s `Display` text and a line ending to the `Console` provider that covers the call; it panics when the write fails.
- [`print`](#print): Writes Display text without a newline to the covering Console provider; it panics when the write fails.
- [`eprintln`](#eprintln): Like `println`, but it writes the line as error output.
- [`eprint`](#eprint): Writes Display text to stderr without adding a newline.
- [`ScriptedInput`](#ScriptedInput): The deterministic `ConsoleInput` provider: it answers from a list of lines, with no host access.
- [`TerminalSize`](#TerminalSize): The terminal's dimensions in character cells.
- [`ConsoleStream`](#ConsoleStream): The standard output, standard error, and standard input streams.
- [`ConsoleError`](#ConsoleError): The console's heap-free errors: closed, not granted, or another failure code.
- [`StdinHandle`](#StdinHandle): The input's byte reader, as a provider's `stdin` returns it.
- [`Stdin`](#Stdin): Standard input as a `Read` source, returned by `stdin()`.
- [`stdin`](#stdin): Returns the covering provider's input as a `Read` source of its exact bytes.
- [`is_terminal`](#is_terminal): Whether the covering console stream is a terminal.
- [`terminal_size`](#terminal_size): The covering provider's dimensions for the selected stream.

<a id="Console"></a>
## `Console`

```hd
pub trait Console < ?Copy:
    fn stdout(&mut self) -> *mut dyn Write
    fn stderr(&mut self) -> *mut dyn Write
    fn is_terminal(&self, stream: ConsoleStream) -> bool
    fn write_sync(&mut self, text: string) -> Result[void, ConsoleError]
    fn write_error_sync(&mut self, text: string) -> Result[void, ConsoleError]
    fn terminal_size(&self, stream: ConsoleStream) -> Result[TerminalSize?, ConsoleError]
```

The host capability to write unchanged output text and error text.
See [module.console.host-trait](spec/lang/10-modules.md#r-module.console.host-trait).

<a id="Console.stdout"></a>
### `Console.stdout`

```hd
fn stdout(&mut self) -> *mut dyn Write
```

The provider's byte writer for standard output.
See [std-console.output.handle](spec/std/console.md#r-std-console.output.handle).

<a id="Console.stderr"></a>
### `Console.stderr`

```hd
fn stderr(&mut self) -> *mut dyn Write
```

The provider's byte writer for standard error.
See [std-console.output.handle](spec/std/console.md#r-std-console.output.handle).

<a id="Console.is_terminal"></a>
### `Console.is_terminal`

```hd
fn is_terminal(&self, stream: ConsoleStream) -> bool
```

Whether this stream is a terminal; custom providers default to false.
See [std-console.terminal.query](spec/std/console.md#r-std-console.terminal.query).

<a id="Console.terminal_size"></a>
### `Console.terminal_size`

```hd
fn terminal_size(&self, stream: ConsoleStream) -> Result[TerminalSize?, ConsoleError]
```

The requested stream's dimensions, when available.
See [std-console.terminal.size](spec/std/console.md#r-std-console.terminal.size).

<a id="ConsoleInput"></a>
## `ConsoleInput`

```hd
pub trait ConsoleInput < ?Copy:
    fn read_line!(&mut self) -> Result[string?, ConsoleError]
    fn read_all!(&mut self) -> Result[string, ConsoleError]
    fn stdin(&mut self) -> *mut dyn StdinHandle
```

The host capability to read a line of input.
See [std-console.input.decl](spec/std/console.md#r-std-console.input.decl).

<a id="read_line"></a>
## `read_line`

```hd
pub fn read_line!() -> Result[string?, ConsoleError] $ ConsoleInput
```

Returns the next line of input without its line ending, or `.None` at the end of input.
See [std-console.input.read-line](spec/std/console.md#r-std-console.input.read-line).

<a id="read_all"></a>
## `read_all`

```hd
pub fn read_all!() -> Result[string, ConsoleError] $ ConsoleInput
```

Returns all remaining input as text without newline translation.
See [std-console.input.read-all-helper](spec/std/console.md#r-std-console.input.read-all-helper).

<a id="MemoryConsole"></a>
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

The recording `Console` provider: it keeps lossless bytes and text chunks for tests.
See [std-console.buffer.recording-provider](spec/std/console.md#r-std-console.buffer.recording-provider).

<a id="MemoryConsole.new"></a>
### `MemoryConsole.new`

```hd
pub fn new() -> *mut MemoryConsole
```

Returns an empty recording provider.
See [std-console.buffer.install-ref](spec/std/console.md#r-std-console.buffer.install-ref).

<a id="MemoryConsole.output"></a>
### `MemoryConsole.output`

```hd
pub fn output(&self) -> List[string]
```

Text chunks in order; each raw byte write adds one lossily decoded chunk.
See [std-console.buffer.output-text-sync](spec/std/console.md#r-std-console.buffer.output-text-sync).

<a id="MemoryConsole.error_output"></a>
### `MemoryConsole.error_output`

```hd
pub fn error_output(&self) -> List[string]
```

Error chunks in order; each raw byte write adds one lossily decoded chunk.
See [std-console.buffer.error-text-sync](spec/std/console.md#r-std-console.buffer.error-text-sync).

<a id="MemoryConsole.output_bytes"></a>
### `MemoryConsole.output_bytes`

```hd
pub fn output_bytes(&self) -> List[u8]
```

All standard-output bytes, in write order, without text decoding.
See [std-console.buffer.byte-views](spec/std/console.md#r-std-console.buffer.byte-views).

<a id="MemoryConsole.error_output_bytes"></a>
### `MemoryConsole.error_output_bytes`

```hd
pub fn error_output_bytes(&self) -> List[u8]
```

All standard-error bytes, in write order, without text decoding.
See [std-console.buffer.byte-views](spec/std/console.md#r-std-console.buffer.byte-views).

<a id="println"></a>
## `println`

```hd
pub fn println[T < ?Copy & Display](value: T) -> void $ Console
```

Writes `value`'s `Display` text and a line ending to the `Console` provider that covers the call; it panics when the write fails.
See [module.console.println-one-write-sync](spec/lang/10-modules.md#r-module.console.println-one-write-sync).

<a id="print"></a>
## `print`

```hd
pub fn print[T < ?Copy & Display](value: T) -> void $ Console
```

Writes Display text without a newline to the covering Console provider; it panics when the write fails.
See [std-console.print.decl](spec/std/console.md#r-std-console.print.decl).

<a id="eprintln"></a>
## `eprintln`

```hd
pub fn eprintln[T < ?Copy & Display](value: T) -> void $ Console
```

Like `println`, but it writes the line as error output.
See [std-console.eprintln.decl](spec/std/console.md#r-std-console.eprintln.decl).

<a id="eprint"></a>
## `eprint`

```hd
pub fn eprint[T < ?Copy & Display](value: T) -> void $ Console
```

Writes Display text to stderr without adding a newline.
See [std-console.eprint.decl](spec/std/console.md#r-std-console.eprint.decl).

<a id="ScriptedInput"></a>
## `ScriptedInput`

```hd
pub struct ScriptedInput:
    # private fields omitted
```

The deterministic `ConsoleInput` provider: it answers from a list of lines, with no host access.
See [std-console.scripted.decl](spec/std/console.md#r-std-console.scripted.decl).

<a id="ScriptedInput.new"></a>
### `ScriptedInput.new`

```hd
pub fn new(lines: List[string]) -> *mut ScriptedInput
```

Returns the provider that answers `lines` in order, then the end of input.
See [std-console.scripted.new-ref](spec/std/console.md#r-std-console.scripted.new-ref).

<a id="TerminalSize"></a>
## `TerminalSize`

```hd
pub struct TerminalSize:
    pub columns: u16
    pub rows: u16
```

The terminal's dimensions in character cells.
See [std-console.terminal.size-type](spec/std/console.md#r-std-console.terminal.size-type).

<a id="ConsoleStream"></a>
## `ConsoleStream`

```hd
pub enum ConsoleStream:
    Stdout
    Stderr
    Stdin
```

The standard output, standard error, and standard input streams.
See [module.console.error.not-granted-stream](spec/lang/10-modules.md#r-module.console.error.not-granted-stream).

<a id="ConsoleError"></a>
## `ConsoleError`

```hd
pub enum ConsoleError:
    Closed
    NotGranted(stream: ConsoleStream)
    Other(code: i32)
```

The console's heap-free errors: closed, not granted, or another failure code.
See [module.console.error.coded-variants](spec/lang/10-modules.md#r-module.console.error.coded-variants).

<a id="StdinHandle"></a>
## `StdinHandle`

```hd
pub trait StdinHandle < ?Copy & Read
```

The input's byte reader, as a provider's `stdin` returns it.
See [std-console.stdin.handle](spec/std/console.md#r-std-console.stdin.handle).

<a id="Stdin"></a>
## `Stdin`

```hd
pub struct Stdin:
    # private fields omitted
```

Standard input as a `Read` source, returned by `stdin()`.
See [std-console.stdin.decl](spec/std/console.md#r-std-console.stdin.decl).

<a id="stdin"></a>
## `stdin`

```hd
pub fn stdin() -> Stdin $ ConsoleInput
```

Returns the covering provider's input as a `Read` source of its exact bytes.
See [std-console.stdin.decl](spec/std/console.md#r-std-console.stdin.decl).

<a id="is_terminal"></a>
## `is_terminal`

```hd
pub fn is_terminal(stream: ConsoleStream) -> bool $ Console
```

Whether the covering console stream is a terminal.
See [std-console.terminal.query](spec/std/console.md#r-std-console.terminal.query).

<a id="terminal_size"></a>
## `terminal_size`

```hd
pub fn terminal_size(stream: ConsoleStream) -> Result[TerminalSize?, ConsoleError] $ Console
```

The covering provider's dimensions for the selected stream.
See [std-console.terminal.size](spec/std/console.md#r-std-console.terminal.size).

Reference: [std.console](spec/std/console.md)
