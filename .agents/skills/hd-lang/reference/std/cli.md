# Module `std.cli`

The command line: the host capability `Args`, a declaration builder, and parsed options.

## Structs

- [`Arg`](#Arg): One declaration.
- [`ArgParser`](#ArgParser): A command line's declarations, changed in place through its mutable reference.
- [`Parsed`](#Parsed)
- [`Short`](#Short): A field's short option spelling; its long name stays unchanged.
- [`Positional`](#Positional): Marks a CLI-readable field as positional.
- [`ScriptedArgs`](#ScriptedArgs): The deterministic `Args` provider: a fixed list of arguments, with no host access.

## Enums

- [`ArgKind`](#ArgKind)
- [`CliError`](#CliError): Why parsing failed: an unknown option, a missing value or positional, an unexpected value, or a value that does not read as its type.

## Traits

- [`Cli`](#Cli): A type read from command-line declarations and parsed values.
- [`Args`](#Args): The host capability to read the process's arguments.

## Functions

- [`short`](#short): Declares a short option for a CLI-readable field.
- [`positional`](#positional): Declares a positional field, in declaration order.
- [`args`](#args): The process's arguments after the program name.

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

<a id="ArgParser.new"></a>
### `ArgParser.new`

```hd
pub fn new(program: string, about: string = "") -> *mut ArgParser
```

<a id="ArgParser.arg"></a>
### `ArgParser.arg`

```hd
pub fn arg(*mut self, arg: Arg) -> *mut ArgParser
```

<a id="ArgParser.command"></a>
### `ArgParser.command`

```hd
pub fn command(*mut self, name: string, parser: ArgParser) -> *mut ArgParser
```

Adds a command's parser by value; its options belong only to that command.

<a id="ArgParser.parse"></a>
### `ArgParser.parse`

```hd
pub fn parse(&self, arguments: List[string]) -> Result[Parsed, CliError]
```

<a id="ArgParser.parse_args"></a>
### `ArgParser.parse_args`

```hd
pub fn parse_args(&self) -> Result[Parsed, CliError] $ Args
```

<a id="ArgParser.usage"></a>
### `ArgParser.usage`

```hd
pub fn usage(&self) -> string
```

<a id="Parsed"></a>
## `Parsed`

```hd
pub struct Parsed:
    # private fields omitted
```

<a id="Parsed.command"></a>
### `Parsed.command`

```hd
pub fn command(&self) -> (string, Parsed)?
```

The selected command and a copy of its parsed arguments, when present.

<a id="Parsed.positionals"></a>
### `Parsed.positionals`

```hd
pub fn positionals(&self) -> List[string]
```

A copy of every positional in input order, including extra positionals.

<a id="Parsed.flag"></a>
### `Parsed.flag`

```hd
pub fn flag(&self, name: string) -> bool
```

True when the flag `name` was present.
See [std-cli.parsed.flag-borrowed](spec/std/cli.md#r-std-cli.parsed.flag-borrowed).

<a id="Parsed.value"></a>
### `Parsed.value`

```hd
pub fn value(&self, name: string) -> string?
```

The value of the option `name`, in `.Some`, or `.None` when it was absent.
See [std-cli.parsed.named-value-borrowed](spec/std/cli.md#r-std-cli.parsed.named-value-borrowed).

<a id="Parsed.values"></a>
### `Parsed.values`

```hd
pub fn values(&self, name: string) -> List[string]
```

A copy of every value of the named option or positional, in argument order.

<a id="Parsed.value_as"></a>
### `Parsed.value_as`

```hd
pub fn value_as[T < Parse[Error = E], E < Display](&self, name: string) -> Result[T?, CliError]
```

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

<a id="CliError.exit_code"></a>
### `CliError.exit_code`

```hd
pub fn exit_code(self) -> ExitCode
```

Help exits successfully; a usage error exits with status 2.
See [std-cli.error.exit-code-help](spec/std/cli.md#r-std-cli.error.exit-code-help).

<a id="CliError.exit"></a>
### `CliError.exit`

```hd
pub fn exit(self) -> ExitCode $ Console
```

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

<a id="ScriptedArgs.new"></a>
### `ScriptedArgs.new`

```hd
pub fn new(program: string, values: List[string]) -> ScriptedArgs
```

Returns the provider whose arguments are `program` then `values`.
See [std-cli.scripted-args.new](spec/std/cli.md#r-std-cli.scripted-args.new).

Reference: [std.cli](spec/std/cli.md)
