# Module `std.console`

The console: `println`, `eprintln`, standard input, and a recording provider for tests.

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

`impl MemoryConsole`

<h3 id="MemoryConsole.new"><code>pub fn new() -&gt; *mut MemoryConsole</code></h3>

Returns an empty recording provider.

<h3 id="MemoryConsole.output"><code>pub fn output(&amp;self) -&gt; List[string]</code></h3>

Text chunks in order; each raw byte write adds one lossily decoded chunk.

<h3 id="MemoryConsole.error_output"><code>pub fn error_output(&amp;self) -&gt; List[string]</code></h3>

Error chunks in order; each raw byte write adds one lossily decoded chunk.

<h3 id="MemoryConsole.output_bytes"><code>pub fn output_bytes(&amp;self) -&gt; List[u8]</code></h3>

All standard-output bytes, in write order, without text decoding.

<h3 id="MemoryConsole.error_output_bytes"><code>pub fn error_output_bytes(&amp;self) -&gt; List[u8]</code></h3>

All standard-error bytes, in write order, without text decoding.

<a id="ScriptedInput"></a>
## `ScriptedInput`

```hd
pub struct ScriptedInput:
    # private fields omitted
```

The deterministic `ConsoleInput` provider: it answers from a list of lines, with no host access.

`impl ScriptedInput`

<h3 id="ScriptedInput.new"><code>pub fn new(lines: List[string]) -&gt; *mut ScriptedInput</code></h3>

Returns the provider that answers `lines` in order, then the end of input.

<a id="TerminalSize"></a>
## `TerminalSize`

```hd
pub struct TerminalSize:
    pub columns: u16
    pub rows: u16
```

The terminal's dimensions in character cells.

<a id="Stdin"></a>
## `Stdin`

```hd
pub struct Stdin:
    # private fields omitted
```

Standard input as a `Read` source, returned by `stdin()`.

<a id="ConsoleStream"></a>
## `ConsoleStream`

```hd
pub enum ConsoleStream:
    Stdout
    Stderr
    Stdin
```

The standard output, standard error, and standard input streams.

<a id="ConsoleError"></a>
## `ConsoleError`

```hd
pub enum ConsoleError:
    Closed
    NotGranted(stream: ConsoleStream)
    Other(code: i32)
```

The console's heap-free errors: closed, not granted, or another failure code.

<a id="Console"></a>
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

The host capability to write unchanged output text and error text.

<h3 id="Console.stdout"><code>fn stdout(&amp;mut self) -&gt; *mut dyn Write</code></h3>

The provider's byte writer for standard output.

<h3 id="Console.stderr"><code>fn stderr(&amp;mut self) -&gt; *mut dyn Write</code></h3>

The provider's byte writer for standard error.

<h3 id="Console.is_terminal"><code>fn is_terminal(&amp;self, stream: ConsoleStream) -&gt; bool</code></h3>

Whether this stream is a terminal; custom providers default to false.

<h3 id="Console.terminal_size"><code>fn terminal_size(&amp;self, stream: ConsoleStream) -&gt; Result[TerminalSize?, ConsoleError]</code></h3>

The requested stream's dimensions, when available.

<a id="ConsoleInput"></a>
## `ConsoleInput`

```hd
pub trait ConsoleInput:
    fn read_line!(&mut self) -> Result[string?, ConsoleError]
    fn read_all!(&mut self) -> Result[string, ConsoleError]
    fn stdin(&mut self) -> *mut dyn StdinHandle
```

The host capability to read a line of input.

<a id="StdinHandle"></a>
## `StdinHandle`

```hd
pub trait StdinHandle < Read
```

The input's byte reader, as a provider's `stdin` returns it.

<a id="read_line"></a>
## `read_line`

```hd
pub fn read_line!() -> Result[string?, ConsoleError] $ ConsoleInput
```

Returns the next line of input without its line ending, or `.None` at the end of input.

<a id="read_all"></a>
## `read_all`

```hd
pub fn read_all!() -> Result[string, ConsoleError] $ ConsoleInput
```

Returns all remaining input as text without newline translation.

<a id="println"></a>
## `println`

```hd
pub fn println[T < Display](value: T) -> void $ Console
```

Writes `value`'s `Display` text and a line ending to the `Console` provider that covers the call; it panics when the write fails.

<a id="print"></a>
## `print`

```hd
pub fn print[T < Display](value: T) -> void $ Console
```

Writes Display text without a newline to the covering Console provider; it panics when the write fails.

<a id="eprintln"></a>
## `eprintln`

```hd
pub fn eprintln[T < Display](value: T) -> void $ Console
```

Like `println`, but it writes the line as error output.

<a id="eprint"></a>
## `eprint`

```hd
pub fn eprint[T < Display](value: T) -> void $ Console
```

Writes Display text to stderr without adding a newline.

<a id="stdin"></a>
## `stdin`

```hd
pub fn stdin() -> Stdin $ ConsoleInput
```

Returns the covering provider's input as a `Read` source of its exact bytes.

<a id="is_terminal"></a>
## `is_terminal`

```hd
pub fn is_terminal(stream: ConsoleStream) -> bool $ Console
```

Whether the covering console stream is a terminal.

<a id="terminal_size"></a>
## `terminal_size`

```hd
pub fn terminal_size(stream: ConsoleStream) -> Result[TerminalSize?, ConsoleError] $ Console
```

The covering provider's dimensions for the selected stream.

Reference: [std.console](https://herringtondarkholme.github.io/hd-lang/std/console.html)
