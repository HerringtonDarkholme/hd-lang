# Module `std.cli`

The command line: the host capability `Args`, a declaration builder, and parsed options.

<a id="ArgKind"></a>
## `ArgKind`

```hd
pub enum ArgKind:
    Flag
    Option
    Positional
```

<a id="Arg"></a>
## `Arg`

```hd
pub struct Arg:
    pub name: string
    pub kind: ArgKind = .Option
    pub short: char? = .None
    pub help: string = ""
    pub required: bool = false
    pub choices: List[string] = []
    pub repeated: bool = false
```

One declaration. Options take a value, flags do not, and positionals follow declaration order.

<a id="ArgParser"></a>
## `ArgParser`

```hd
pub struct ArgParser:
    # private fields omitted
```

A command line's declarations, changed in place through its mutable reference.

`impl ArgParser`

<h3 id="ArgParser.new"><code>pub fn new(program: string, about: string = &quot;&quot;) -&gt; *mut ArgParser</code></h3>

<h3 id="ArgParser.arg"><code>pub fn arg(*mut self, arg: Arg) -&gt; *mut ArgParser</code></h3>

<h3 id="ArgParser.command"><code>pub fn command(*mut self, name: string, parser: ArgParser) -&gt; *mut ArgParser</code></h3>

Adds a command's parser by value; its options belong only to that command.

<h3 id="ArgParser.parse"><code>pub fn parse(&amp;self, arguments: List[string]) -&gt; Result[Parsed, CliError]</code></h3>

<h3 id="ArgParser.parse_args"><code>pub fn parse_args(&amp;self) -&gt; Result[Parsed, CliError] $ Args</code></h3>

<h3 id="ArgParser.usage"><code>pub fn usage(&amp;self) -&gt; string</code></h3>

<a id="Parsed"></a>
## `Parsed`

```hd
pub struct Parsed:
    # private fields omitted
```

`impl Parsed`

<h3 id="Parsed.command"><code>pub fn command(&amp;self) -&gt; (string, Parsed)?</code></h3>

The selected command and a copy of its parsed arguments, when present.

<h3 id="Parsed.positionals"><code>pub fn positionals(&amp;self) -&gt; List[string]</code></h3>

A copy of every positional in input order, including extra positionals.

<h3 id="Parsed.flag"><code>pub fn flag(&amp;self, name: string) -&gt; bool</code></h3>

True when the flag `name` was present.
See [std-cli.parsed.flag-borrowed](spec/std/cli.md#r-std-cli.parsed.flag-borrowed).

<h3 id="Parsed.value"><code>pub fn value(&amp;self, name: string) -&gt; string?</code></h3>

The value of the option `name`, in `.Some`, or `.None` when it was absent.
See [std-cli.parsed.named-value-borrowed](spec/std/cli.md#r-std-cli.parsed.named-value-borrowed).

<h3 id="Parsed.values"><code>pub fn values(&amp;self, name: string) -&gt; List[string]</code></h3>

A copy of every value of the named option or positional, in argument order.

<h3 id="Parsed.value_as"><code>pub fn value_as[T &lt; Parse[Error = E], E &lt; Display](&amp;self, name: string) -&gt; Result[T?, CliError]</code></h3>

The value of the option `name` read as a `T`: `.None` when absent, an error naming the option when unreadable.
See [std-cli.parsed.value-as-borrowed](spec/std/cli.md#r-std-cli.parsed.value-as-borrowed).

<a id="CliError"></a>
## `CliError`

```hd
pub enum CliError:
    UnknownOption(text: string)
    MissingValue(name: string)
    UnexpectedValue(name: string)
    MissingArgument(name: string)
    InvalidValue(name: string, reason: string)
    UnknownCommand(text: string)
    MissingCommand
    Help(usage: string)
```

Why parsing failed: an unknown option, a missing value or positional, an unexpected value, or a value that does not read as its type.
Help holds the command's usage text and stops parsing immediately.
See [std-cli.error.required-argument](spec/std/cli.md#r-std-cli.error.required-argument).

`impl CliError`

<h3 id="CliError.exit_code"><code>pub fn exit_code(self) -&gt; ExitCode</code></h3>

Help exits successfully; a usage error exits with status 2.
See [std-cli.error.exit-code-help](spec/std/cli.md#r-std-cli.error.exit-code-help).

<h3 id="CliError.exit"><code>pub fn exit(self) -&gt; ExitCode $ Console</code></h3>

Writes help to stdout or a usage error to stderr, then returns its status.
See [std-cli.error.exit-help](spec/std/cli.md#r-std-cli.error.exit-help).

<a id="Cli"></a>
## `Cli`

```hd
pub trait Cli:
    fn declare(parser: *mut ArgParser, arg: Arg) -> void
    fn read(parsed: Parsed, arg: Arg) -> Result[Self, CliError]
    fn parser() -> *mut ArgParser
    fn parse(arguments: List[string]) -> Result[Self, CliError]
    fn parse_args() -> Result[Self, CliError] $ Args
```

A type read from command-line declarations and parsed values.
See [std-cli.typed.trait](spec/std/cli.md#r-std-cli.typed.trait).

<a id="Short"></a>
## `Short`

```hd
pub struct Short[F < Cli]:
    pub letter: char
```

A field's short option spelling; its long name stays unchanged.
See [std-cli.short.fact](spec/std/cli.md#r-std-cli.short.fact).

<a id="short"></a>
## `short`

```hd
pub fn short[F < Cli](letter: char) -> Short[F]
```

Declares a short option for a CLI-readable field.
See [std-cli.short.constructor](spec/std/cli.md#r-std-cli.short.constructor).

<a id="Positional"></a>
## `Positional`

```hd
pub struct Positional[F < Cli]
```

Marks a CLI-readable field as positional.
See [std-cli.positional.fact](spec/std/cli.md#r-std-cli.positional.fact).

<a id="positional"></a>
## `positional`

```hd
pub fn positional[F < Cli]() -> Positional[F]
```

Declares a positional field, in declaration order.
See [std-cli.positional.constructor](spec/std/cli.md#r-std-cli.positional.constructor).

<a id="Args"></a>
## `Args`

```hd
pub trait Args:
    fn program(&self) -> string
    fn list(&self) -> List[string]
```

The host capability to read the process's arguments.
See [std-cli.args.decl](spec/std/cli.md#r-std-cli.args.decl).

<a id="args"></a>
## `args`

```hd
pub fn args() -> List[string] $ Args
```

The process's arguments after the program name.
See [std-cli.args.helper](spec/std/cli.md#r-std-cli.args.helper).

<a id="ScriptedArgs"></a>
## `ScriptedArgs`

```hd
pub struct ScriptedArgs:
    # private fields omitted
```

The deterministic `Args` provider: a fixed list of arguments, with no host access.
See [std-cli.scripted-args.decl](spec/std/cli.md#r-std-cli.scripted-args.decl).

`impl ScriptedArgs`

<h3 id="ScriptedArgs.new"><code>pub fn new(program: string, values: List[string]) -&gt; ScriptedArgs</code></h3>

Returns the provider whose arguments are `program` then `values`.
See [std-cli.scripted-args.new](spec/std/cli.md#r-std-cli.scripted-args.new).

Reference: [std.cli](spec/std/cli.md)
