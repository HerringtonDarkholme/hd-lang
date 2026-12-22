# Module `std.host`

The host around the program: environment variables, system facts, directories and signals.

std.host.Signal  pub enum Signal  A portable operating-system notification: `Interrupt` (Ctrl-C), `Terminate` or `Hangup`.
std.host.Signals  pub trait Signals  The capability to wait for the next notification of one kind.
std.host.ScriptedSignals  pub struct ScriptedSignals  The test `std.host.Signals` provider: each kind has its own scripted supply.
std.host.Env  pub trait Env  The capability to read the process's environment variables.
std.host.env  pub fn env(name: string) -> string? $ Env  Returns the value of the variable `name`, or `.None` when it is not set.
std.host.vars  pub fn vars() -> List[(string, string)] $ Env  Returns the current name and value pairs as a list.
std.host.env_as  pub fn env_as[T < Parse[Error = E], E < Display](name: string) -> Result[T?, HostError] $ Env  Returns the variable `name` read as a `T`, such as a number or bool.
std.host.env_decode  pub fn env_decode[T < Deserialize](prefix: string = "") -> Result[T, HostError] $ Env  Reads a record from its environment variables.
std.host.HostError  pub enum HostError  Why a host read failed.
std.host.ScriptedEnv  pub struct ScriptedEnv  The test `std.host.Env` provider: a fixed map of variables, with no access to the host.
std.host.Sys  pub trait Sys  The capability to read system facts and locations: operating system, architecture, host name, CPU count and directories.
std.host.current_dir  pub fn current_dir() -> Result[Path, HostError] $ Sys  Returns the program's working directory.
std.host.current_exe  pub fn current_exe() -> Result[Path, HostError] $ Sys  Returns the path of the `hd` launcher, not a module path.
std.host.home_dir  pub fn home_dir() -> Result[Path?, HostError] $ Env + Sys  Returns the user's home directory, or `.None` when there is none.
std.host.config_dir  pub fn config_dir() -> Result[Path?, HostError] $ Env + Sys  Returns the user's configuration directory, without creating it.
std.host.cache_dir  pub fn cache_dir() -> Result[Path?, HostError] $ Env + Sys  Returns the user's cache directory, without creating it.
std.host.temp_dir  pub fn temp_dir() -> Path $ Env  Returns the directory for temporary files, read from the environment, without creating or checking it.
std.host.ScriptedSys  pub struct ScriptedSys  The test `std.host.Sys` provider: facts read from a map, and paths resolved lexically.
std.host.SplitPaths  pub struct SplitPaths  The lazy iterator that `std.host.split_paths` returns, of the entries of a `PATH` string.
std.host.split_paths  pub fn split_paths(text: string) -> SplitPaths  Returns the entries of a `PATH`-style `text`, split by the platform's separator and quoting rules.
std.host.join_paths  pub fn join_paths[I < Iterable[Path]](paths: I) -> Result[string, HostError]  Joins path entries into a `PATH`-style string with the platform's separator.
