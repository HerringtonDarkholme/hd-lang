# Module `std.cli`

Parse command-line options, flags and positional arguments and show usage.

std.cli.ArgKind  pub enum ArgKind  What kind of argument an `std.cli.Arg` is.
std.cli.Arg  pub struct Arg  The declaration of one argument: its name, kind, help text and rules.
std.cli.ArgParser  pub struct ArgParser  A command line's declarations, built up with `std.cli.ArgParser.arg` and `command`.
std.cli.Parsed  pub struct Parsed  The result of parsing a command line.
std.cli.CliError  pub enum CliError  Why parsing a command line failed.
std.cli.Cli  pub trait Cli  A type that can be read from a command line, usually by deriving it.
std.cli.Short  pub struct Short[F < Cli]  A field's short option spelling; its long name stays unchanged.
std.cli.short  pub fn short[F < Cli](letter: char) -> Short[F]  Gives a field a one-letter option, such as `-n`, as well as its long name.
std.cli.Positional  pub struct Positional[F < Cli]  Marks a CLI-readable field as positional.
std.cli.positional  pub fn positional[F < Cli]() -> Positional[F]  Makes a field a positional argument, given by its place on the command line.
std.cli.Args  pub trait Args  The capability to read the process's command-line arguments.
std.cli.args  pub fn args() -> List[string] $ Args  Returns the command-line arguments after the program name.
std.cli.ScriptedArgs  pub struct ScriptedArgs  The test `std.cli.Args` provider: a fixed program name and argument list.
