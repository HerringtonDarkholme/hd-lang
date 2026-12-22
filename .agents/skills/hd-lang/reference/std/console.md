# Module `std.console`

Print text, read from standard input, and test programs that do both.

std.console.Console  pub trait Console  The capability to write standard output and standard error.
std.console.ConsoleInput  pub trait ConsoleInput  The capability to read standard input.
std.console.read_line  pub fn read_line!() -> Result[string?, ConsoleError] $ ConsoleInput  Reads the next line of input, without its line ending.
std.console.read_all  pub fn read_all!() -> Result[string, ConsoleError] $ ConsoleInput  Reads all the remaining input as one string.
std.console.MemoryConsole  pub struct MemoryConsole  The test `std.console.Console`: it records everything written instead of showing it.
std.console.println  pub fn println[T < Display](value: T) -> void $ Console  Prints `value` as text, followed by a newline, to standard output.
std.console.print  pub fn print[T < Display](value: T) -> void $ Console  Prints `value` as text to standard output, with no newline.
std.console.eprintln  pub fn eprintln[T < Display](value: T) -> void $ Console  Prints `value` and a newline to standard error.
std.console.eprint  pub fn eprint[T < Display](value: T) -> void $ Console  Prints `value` to standard error, with no newline.
std.console.ScriptedInput  pub struct ScriptedInput  The test `std.console.ConsoleInput`: it answers with the lines you give it, then the end of input.
std.console.TerminalSize  pub struct TerminalSize  The size of a terminal in character cells.
std.console.ConsoleStream  pub enum ConsoleStream  Names one of the three standard streams: output, error or input.
std.console.ConsoleError  pub enum ConsoleError  Why a console call failed.
std.console.StdinHandle  pub trait StdinHandle < Read  A source of standard input bytes that a console provider returns from `std.console.stdin`.
std.console.Stdin  pub struct Stdin  Standard input as a `Read` source of its exact bytes.
std.console.stdin  pub fn stdin() -> Stdin $ ConsoleInput  Returns standard input as a `Read` source of its exact bytes.
std.console.is_terminal  pub fn is_terminal(stream: ConsoleStream) -> bool $ Console  Tells whether `stream` is connected to a terminal.
std.console.terminal_size  pub fn terminal_size(stream: ConsoleStream) -> Result[TerminalSize?, ConsoleError] $ Console  Returns the size of the terminal behind `stream`, or `.None` when it has none.
