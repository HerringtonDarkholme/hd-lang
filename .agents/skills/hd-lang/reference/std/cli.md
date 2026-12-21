# Module `std.cli`

Parse command-line options, flags and positional arguments and show usage.

## Choosing a parser

For a command such as `tool --verbose -n 3 input.txt`, choose how to
describe the arguments.

- For a typed interface, derive [`Cli`] on a struct and call `parse_args`
  on it. The fields define the options.
- To build an [`ArgParser`], start with `ArgParser::new` and add each
  [`Arg`] with [`ArgParser.arg`]. Add a nested parser with `command`
  for each subcommand.

## Reading the result

Call `parse_args` for the real command line. On the returned [`Parsed`],
use [`Parsed.flag`] for flags, [`Parsed.value`] for option values,
[`Parsed.value_as`] for typed reads and [`Parsed.positionals`] for
positional arguments.

A bad command line gives a [`CliError`]. The `--help` flag requests usage
text. [`CliError.exit`] prints the error or help and returns the exit status.

## Arguments in tests

A function that reads arguments declares `$ Args`. A program run by `hd`
gets real arguments. In a test, install [`ScriptedArgs`] or call `parse`
with a list.

## Examples

```hd
use std.cli.{Arg, ArgKind, ArgParser}

parser := ArgParser::new("greet", "Say hello")
parser.arg(Arg { name: "name", kind: .Positional, required: true, help: "Who to greet" })
parser.arg(Arg { name: "shout", kind: .Flag, short: .Some('s'), help: "Use capitals" })
parsed := parser.parse(["-s", "ada"]).unwrap()
assert(parsed.flag("shout"))
assert_equal(parsed.value("name"), .Some("ada"))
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

The declaration of one argument: its name, kind, help text and rules.

`name` is the long name (`--name`) or, for a positional, the label in usage.
Set [`short`] for a one-letter form, `required` to make it mandatory,
`choices` to limit the values, and `repeated` to allow it more than once.

### Examples

```hd
use std.cli.{Arg, ArgParser}

parser := ArgParser::new("build")
parser.arg(Arg { name: "mode", short: .Some('m'), choices: ["debug", "release"], help: "Build mode" })
assert_equal(parser.parse(["--mode", "release"]).unwrap().value("mode"), .Some("release"))
assert(parser.parse(["--mode", "fast"]).is_err())
```

<a id="ArgParser"></a>
## `ArgParser`

```hd
pub struct ArgParser:
    # private fields omitted
```

A command line's declarations, built up with [`ArgParser.arg`] and `command`.

Create one with `ArgParser::new`, add arguments, then call `parse` or
`parse_args`. [`ArgParser.usage`] gives the help text, which `--help` also returns. A
parser is mutable and shared, so the builder calls chain.

### Examples

```hd
use std.cli.{Arg, ArgParser}

parser := ArgParser::new("copy", "Copy a file")
parser.arg(Arg { name: "from", kind: .Positional, required: true })
parser.arg(Arg { name: "to", kind: .Positional, required: true })
parsed := parser.parse(["a.txt", "b.txt"]).unwrap()
assert_equal(parsed.positionals(), ["a.txt", "b.txt"])
```

`impl ArgParser`

<h3 id="ArgParser.new"><code>pub fn new(program: string, about: string = &quot;&quot;) -&gt; *mut ArgParser</code></h3>

Returns a parser for `program` with an optional one-line description.

The program name and description appear in the usage text.

#### Examples

```hd
use std.cli.ArgParser

parser := ArgParser::new("tool", "Does a thing")
assert(parser.usage().contains("tool"))
```

<h3 id="ArgParser.arg"><code>pub fn arg(*mut self, arg: Arg) -&gt; *mut ArgParser</code></h3>

Adds an argument declaration and returns the parser, so calls chain.

#### Panics

Panics on a declaration that cannot work, such as a name used twice.

#### Examples

```hd
use std.cli.{Arg, ArgParser}

parser := ArgParser::new("tool").arg(Arg { name: "quiet", kind: .Flag })
assert(parser.parse(["--quiet"]).unwrap().flag("quiet"))
```

<h3 id="ArgParser.command"><code>pub fn command(*mut self, name: string, parser: ArgParser) -&gt; *mut ArgParser</code></h3>

Adds a subcommand with its own parser, as in `git commit`.

The subcommand's options belong to it alone. Read the chosen one with
[`Parsed.command`]. A parser with positional arguments cannot take
commands.

#### Panics

Panics when the parser has positionals or the name is already used.

#### Examples

```hd
use std.cli.{Arg, ArgParser}

build := ArgParser::new("build")
build.arg(Arg { name: "release", kind: .Flag })
tool := ArgParser::new("tool")
tool.command("build", (*build).clone())
parsed := tool.parse(["build", "--release"]).unwrap()
let (name, sub) = parsed.command().unwrap()
assert_equal(name, "build")
assert(sub.flag("release"))
```

<h3 id="ArgParser.parse"><code>pub fn parse(&amp;self, arguments: List[string]) -&gt; Result[Parsed, CliError]</code></h3>

Parses a list of arguments, not including the program name.

Use it in tests, or when the arguments come from somewhere other than
the process. Use [`ArgParser.parse_args`] to read the real command line.

#### Errors

Returns a [`CliError`] for an unknown option, a missing value or argument,
a value outside `choices`, or `--help`, which is `.Help(usage)`.

#### Examples

```hd
use std.cli.{Arg, ArgParser, CliError}

parser := ArgParser::new("tool")
parser.arg(Arg { name: "count" })
assert_equal(parser.parse(["--count", "3"]).unwrap().value("count"), .Some("3"))
assert(parser.parse(["--bogus"]).is_err())
```

<h3 id="ArgParser.parse_args"><code>pub fn parse_args(&amp;self) -&gt; Result[Parsed, CliError] $ Args</code></h3>

Parses the program's real command line.

It is [`ArgParser.parse`] applied to the arguments from the [`Args`] capability.

#### Errors

Returns a [`CliError`], as `parse` does.

#### Examples

```hd
use std.cli.{Arg, ArgParser, Args, ScriptedArgs}

parser := ArgParser::new("tool")
parser.arg(Arg { name: "name" })
$.with(Args=ScriptedArgs::new("tool", ["--name", "ada"])):
    assert_equal(parser.parse_args().unwrap().value("name"), .Some("ada"))
```

<h3 id="ArgParser.usage"><code>pub fn usage(&amp;self) -&gt; string</code></h3>

Returns the help text: the program, its description, and each argument.

#### Examples

```hd
use std.cli.{Arg, ArgParser}

parser := ArgParser::new("tool", "Does a thing")
parser.arg(Arg { name: "count", help: "How many" })
usage := parser.usage()
assert(usage.contains("--count"))
assert(usage.contains("How many"))
```

<a id="Parsed"></a>
## `Parsed`

```hd
pub struct Parsed:
    # private fields omitted
```

The result of parsing a command line.

Ask it for what you declared: `flag(name)`, `value(name)`, `values(name)`
for a repeated argument, `positionals()`, and `value_as::[T](name)` to read
a value as a number or other type. `command()` gives the chosen subcommand.

### Examples

```hd
use std.cli.{Arg, ArgParser}

parser := ArgParser::new("tool")
parser.arg(Arg { name: "n" })
parser.arg(Arg { name: "v", kind: .Flag })
parsed := parser.parse(["--n", "5", "--v", "extra"]).unwrap()
assert_equal(parsed.value("n"), .Some("5"))
assert(parsed.flag("v"))
assert_equal(parsed.positionals(), ["extra"])
```

`impl Parsed`

<h3 id="Parsed.command"><code>pub fn command(&amp;self) -&gt; (string, Parsed)?</code></h3>

Returns the selected subcommand's name and its parsed arguments, or
`.None`.

#### Examples

```hd
use std.cli.ArgParser

parser := ArgParser::new("tool")
assert(parser.parse([]).unwrap().command().is_none())
```

<h3 id="Parsed.positionals"><code>pub fn positionals(&amp;self) -&gt; List[string]</code></h3>

Returns the positional arguments in the order given, including extra
ones.

#### Examples

```hd
use std.cli.ArgParser

parsed := ArgParser::new("tool").parse(["a", "b"]).unwrap()
assert_equal(parsed.positionals(), ["a", "b"])
```

<h3 id="Parsed.flag"><code>pub fn flag(&amp;self, name: string) -&gt; bool</code></h3>

Tells whether the flag `name` was given.

#### Examples

```hd
use std.cli.{Arg, ArgParser}

parser := ArgParser::new("tool").arg(Arg { name: "force", kind: .Flag })
assert(parser.parse(["--force"]).unwrap().flag("force"))
assert(!parser.parse([]).unwrap().flag("force"))
```

<h3 id="Parsed.value"><code>pub fn value(&amp;self, name: string) -&gt; string?</code></h3>

Returns the value of the option or positional `name`, or `.None` when it
was not given.

For a repeated option this is the last value; use [`Parsed.values`] for all of
them.

#### Examples

```hd
use std.cli.{Arg, ArgParser}

parser := ArgParser::new("tool").arg(Arg { name: "out" })
assert_equal(parser.parse(["--out", "x"]).unwrap().value("out"), .Some("x"))
assert_equal(parser.parse([]).unwrap().value("out"), .None)
```

<h3 id="Parsed.values"><code>pub fn values(&amp;self, name: string) -&gt; List[string]</code></h3>

Returns every value of the option or positional `name`, in the order
given.

Use it with `repeated: true`, as in `-I a -I b`.

#### Examples

```hd
use std.cli.{Arg, ArgParser}

parser := ArgParser::new("tool").arg(Arg { name: "include", repeated: true })
parsed := parser.parse(["--include", "a", "--include", "b"]).unwrap()
assert_equal(parsed.values("include"), ["a", "b"])
```

<h3 id="Parsed.value_as"><code>pub fn value_as[T &lt; Parse[Error = E], E &lt; Display](&amp;self, name: string) -&gt; Result[T?, CliError]</code></h3>

Reads the value of `name` as a `T`, such as a number.

Name the type: `parsed.value_as::[i32]("count")`. Returns `.Ok(.None)`
when the argument was not given.

#### Errors

Returns a `CliError.InvalidValue` naming the option when the text does
not read as a `T`.

#### Examples

```hd
use std.cli.{Arg, ArgParser}

parser := ArgParser::new("tool").arg(Arg { name: "count" })
assert_equal(parser.parse(["--count", "3"]).unwrap().value_as::[i32]("count"), .Ok(.Some(3)))
assert(parser.parse(["--count", "x"]).unwrap().value_as::[i32]("count").is_err())
```

<a id="Short"></a>
## `Short`

```hd
pub struct Short[F < Cli]:
    pub letter: char
```

A field's short option spelling; its long name stays unchanged.

**Fact type.**

```hd
@annotate::[F](.Field)
```

A value of this type is a fact: it annotates fields, written as a decorator on the target. `F` is inferred as the target's type.

<a id="Positional"></a>
## `Positional`

```hd
pub struct Positional[F < Cli]
```

Marks a CLI-readable field as positional.

**Fact type.**

```hd
@annotate::[F](.Field)
```

A value of this type is a fact: it annotates fields, written as a decorator on the target. `F` is inferred as the target's type.

<a id="ScriptedArgs"></a>
## `ScriptedArgs`

```hd
pub struct ScriptedArgs:
    # private fields omitted
```

The test [`Args`] provider: a fixed program name and argument list.

### Examples

```hd
use std.cli.{Args, ScriptedArgs, args}

$.with(Args=ScriptedArgs::new("tool", ["go"])):
    assert_equal(args(), ["go"])
```

`impl ScriptedArgs`

<h3 id="ScriptedArgs.new"><code>pub fn new(program: string, values: List[string]) -&gt; ScriptedArgs</code></h3>

Returns a provider whose program is `program` and whose arguments are
`values`.

#### Examples

```hd
use std.cli.{Args, ScriptedArgs, args}

$.with(Args=ScriptedArgs::new("tool", [])):
    assert(args().is_empty())
```

<a id="ArgKind"></a>
## `ArgKind`

```hd
pub enum ArgKind:
    Flag
    Option
    Positional
```

What kind of argument an [`Arg`] is.

A `Flag` is on or off (`--verbose`). An `Option` takes a value
(`--count 3`). A [`Positional`] is given by its place, with no name on the
command line. The default for an `Arg` is `Option`.

### Examples

```hd
use std.cli.{Arg, ArgKind}

flag := Arg { name: "verbose", kind: .Flag }
assert(flag.kind == ArgKind.Flag)
```

<a id="CliError"></a>
## `CliError`

```hd
@error
pub enum CliError:
    @error("unknown option ${text}")
    UnknownOption(text: string)
    @error("option --${name} needs a value")
    MissingValue(name: string)
    @error("flag --${name} takes no value")
    UnexpectedValue(name: string)
    @error("missing argument ${name}")
    MissingArgument(name: string)
    @error("invalid value for --${name}: ${reason}")
    InvalidValue(name: string, reason: string)
    @error("unknown command $text")
    UnknownCommand(text: string)
    @error("missing command")
    MissingCommand
    @error("$usage")
    Help(usage: string)
```

Why parsing a command line failed.

The variants cover an unknown option or command, an option that needs a
value, a flag given a value, a missing argument or command, and a value that
is invalid. `Help(usage)` is returned for `--help`, with the usage text, and
is not a failure: its exit code is zero.

### Examples

```hd
use std.cli.{Arg, ArgParser, CliError}

parser := ArgParser::new("tool")
match parser.parse(["--help"]):
    .Err(.Help(text)) => assert(text.contains("tool"))
    _ => panic("expected help")
```

`impl CliError`

<h3 id="CliError.exit_code"><code>pub fn exit_code(self) -&gt; ExitCode</code></h3>

Returns the status to exit with: 0 for help, 2 for a usage error.

#### Examples

```hd
use std.cli.{ArgParser, CliError}
use std.process.ExitCode

parser := ArgParser::new("tool")
error := parser.parse(["--bogus"]).unwrap_err()
assert_equal(error.exit_code(), ExitCode(2))
```

<h3 id="CliError.exit"><code>pub fn exit(self) -&gt; ExitCode $ Console</code></h3>

Prints the help to standard output, or the error to standard error, and
returns the status.

Use it as the last step of `main` when parsing fails:
`return error.exit()`.

#### Examples

```hd
use std.cli.ArgParser
use std.console.{Console, MemoryConsole}
use std.process.ExitCode

parser := ArgParser::new("tool")
console := MemoryConsole::new()
$.with(Console=console):
    status := parser.parse(["--bogus"]).unwrap_err().exit()
    assert_equal(status, ExitCode(2))
assert_equal(console.error_output().len(), 1)
```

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

A type that can be read from a command line, usually by deriving it.

Put `@derive(Cli)` on a struct: each field becomes an option, a bool field is a
flag, and `Option`, `List` and numeric fields work as you would expect. Then
`MyArgs::parse_args()` reads the real command line and `MyArgs::parse(list)`
reads a list in a test. Use [`short`] and [`positional`] annotations on fields to
choose their form. For a one-off, use [`ArgParser`] directly.

### Examples

```hd
use std.cli.{Cli, positional, short}

@derive(Cli, Debug, Eq)
struct Compress:
    @positional
    input: string
    @short('l')
    level: u8 = 6
    @short('v')
    verbose: bool

assert_equal(Compress::parse(["notes.txt", "-l", "9", "-v"]), .Ok(Compress { input: "notes.txt", level: 9, verbose: true }))
assert_equal(Compress::parse(["notes.txt"]).unwrap().level, 6)
assert(Compress::parse([]).is_err())
```

<h3 id="Cli.declare"><code>fn declare(parser: *mut ArgParser, arg: Arg) -&gt; void</code></h3>

<h3 id="Cli.read"><code>fn read(parsed: Parsed, arg: Arg) -&gt; Result[Self, CliError]</code></h3>

<h3 id="Cli.parser"><code>fn parser() -&gt; *mut ArgParser</code></h3>

<h3 id="Cli.parse"><code>fn parse(arguments: List[string]) -&gt; Result[Self, CliError]</code></h3>

<h3 id="Cli.parse_args"><code>fn parse_args() -&gt; Result[Self, CliError] $ Args</code></h3>

<a id="Args"></a>
## `Args`

```hd
pub trait Args:
    fn program(&self) -> string
    fn list(&self) -> List[string]
```

The capability to read the process's command-line arguments.

A function that reads them declares `$ Args`. Most code calls `args()` or
[`ArgParser.parse_args`]. In a test, install [`ScriptedArgs`].

### Examples

```hd
use std.cli.{Args, ScriptedArgs, args}

fn count_args!() -> usize $ Args:
    args().len()

$.with(Args=ScriptedArgs::new("tool", ["a", "b"])):
    assert_equal(count_args!(), 2)
```

<h3 id="Args.program"><code>fn program(&amp;self) -&gt; string</code></h3>

<h3 id="Args.list"><code>fn list(&amp;self) -&gt; List[string]</code></h3>

<a id="short"></a>
## `short`

```hd
pub fn short[F < Cli](letter: char) -> Short[F]
```

Gives a field a one-letter option, such as `-n`, as well as its long name.

Use it as a field annotation on a type that derives [`Cli`].

### Examples

```hd
use std.cli.{Cli, short}

@derive(Cli)
struct Compress:
    @short('l')
    level: u8 = 6

assert_equal(Compress::parse(["-l", "1"]).unwrap().level, 1)
assert_equal(Compress::parse(["--level", "2"]).unwrap().level, 2)
```

<a id="positional"></a>
## `positional`

```hd
pub fn positional[F < Cli]() -> Positional[F]
```

Makes a field a positional argument, given by its place on the command line.

Use it as a field annotation on a type that derives [`Cli`].

### Examples

```hd
use std.cli.{Cli, positional}

@derive(Cli)
struct Show:
    @positional
    file: string

assert_equal(Show::parse(["notes.txt"]).unwrap().file, "notes.txt")
assert(Show::parse(["--file", "notes.txt"]).is_err())
```

<a id="args"></a>
## `args`

```hd
pub fn args() -> List[string] $ Args
```

Returns the command-line arguments after the program name.

Use [`ArgParser`] for anything more than a quick look.

### Examples

```hd
use std.cli.{Args, ScriptedArgs, args}

$.with(Args=ScriptedArgs::new("tool", ["--x"])):
    assert_equal(args(), ["--x"])
```

Reference: [std.cli](https://herringtondarkholme.github.io/hd-lang/std/cli.html)
