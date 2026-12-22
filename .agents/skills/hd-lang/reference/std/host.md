# Module `std.host`

The host around the program: environment variables, system facts,
directories and signals.

`std.host.Env` reads environment variables: `env("HOME")`, `env_as::[i32]("PORT")` to
parse one, and `std.host.env_decode` to read a whole record from variables with a
prefix. `std.host.Sys` answers system facts and locations: the current directory, the
home, config and cache directories, the operating system and CPU count.
`std.host.Signals` waits for an interrupt, terminate or hangup. `std.host.split_paths` and
`std.host.join_paths` handle `PATH`-style lists with the platform's separator. Each
is a capability, so a function that reads the environment declares `$ Env`.

Most programs need `std.host.env` and `std.host.env_as`, and `Signals` for a server that shuts
down cleanly.

A program run by `hd` gets the real host. In a test, install `std.host.ScriptedEnv`,
`std.host.ScriptedSys` or `std.host.ScriptedSignals`.

## Examples

```hd
use std.host.{Env, ScriptedEnv, env, env_as}

let values: Map[string, string] = {"HOME": "/home/ada", "PORT": "8080"}
$.with(Env=ScriptedEnv::new(values)):
    assert_equal(env("HOME"), .Some("/home/ada"))
    assert_equal(env_as::[i32]("PORT"), .Ok(.Some(8080)))
    assert_equal(env("MISSING"), .None)
```

## `ScriptedSignals`

```hd
pub struct ScriptedSignals:
    # private fields omitted
```

The test `std.host.Signals` provider: each kind has its own scripted supply.

A wait for a kind with none left suspends until cancelled.


### `ScriptedSignals.new`

```hd
pub fn new(script: List[Signal]) -> *mut ScriptedSignals
```

Returns a provider that answers the listed signals, by kind.


- `impl Signals for ScriptedSignals`

## `ScriptedEnv`

```hd
pub struct ScriptedEnv:
    # private fields omitted
```

The test `std.host.Env` provider: a fixed map of variables, with no access to the host.


### `ScriptedEnv.new`

```hd
pub fn new(values: Map[string, string]) -> ScriptedEnv
```

Returns the provider that answers from `values`.


- `impl Env for ScriptedEnv`
- `impl Debug for ScriptedEnv` (derived)

## `ScriptedSys`

```hd
pub struct ScriptedSys:
    # private fields omitted
```

The test `std.host.Sys` provider: facts read from a map, and paths resolved lexically.

Each fact is the map entry named for its method: `std.host.Sys.os`, `std.host.Sys.arch`, `std.host.Sys.hostname`,
`std.host.Sys.cpu_count`, `std.host.current_dir`, and so on.


### `ScriptedSys.new`

```hd
pub fn new(values: Map[string, string]) -> ScriptedSys
```

Returns the provider whose getters read their matching method-name keys.


- `impl Sys for ScriptedSys`

## `SplitPaths`

```hd
pub struct SplitPaths:
    # private fields omitted
```

The lazy iterator that `std.host.split_paths` returns, of the entries of a `PATH` string.


- `impl Iterator[Path] for SplitPaths`
- `impl Iterable[Path] for SplitPaths`

## `Signal`

```hd
pub enum Signal:
    Interrupt
    Terminate
    Hangup
```

A portable operating-system notification: `Interrupt` (Ctrl-C), `Terminate` or `Hangup`.


- `impl Eq for Signal` (derived)
- `impl Debug for Signal` (derived)

## `HostError`

```hd
@error
pub enum HostError:
    @error("sys access to ${subject} is not granted")
    NotGranted(subject: string)
    @error("sys access to ${name} is not supported")
    Unsupported(name: string)
    @error("$message")
    Other(message: string)
    @error("invalid value for ${name}: ${reason}")
    InvalidValue(name: string, reason: string)
    @error("missing environment variable $name")
    Missing(name: string)
```

Why a host read failed.

`Missing` is an unset required variable, `InvalidValue` text that did not
parse, `NotGranted` an access the program's grant forbids, and `Unsupported`
a fact this host cannot give.


- `impl Display for HostError`
- `impl Error for HostError`
- `impl Debug for HostError` (derived)
- `impl Eq for HostError` (derived)

## `Signals`

```hd
pub trait Signals:
    fn wait!(&self, kind: Signal) -> void
```

The capability to wait for the next notification of one kind.

`wait!(kind)` suspends the task until that signal arrives. Use it to shut a
server down cleanly. In a test, install `std.host.ScriptedSignals`.

### Examples

```hd
use std.host.{ScriptedSignals, Signals}

fn wait_for_interrupt!() -> void:
    $.use(Signals).wait!(.Interrupt)

$.with(Signals=ScriptedSignals::new([.Interrupt])):
    wait_for_interrupt!()
```

## `Env`

```hd
pub trait Env:
    fn get(&self, name: string) -> string?
    fn names(&self) -> List[string]
    fn vars(&self) -> List[(string, string)]
```

The capability to read the process's environment variables.

Most code uses `std.host.env`, `std.host.env_as` or `std.host.vars`. In a test, install `std.host.ScriptedEnv`.


### `Env.vars`

```hd
fn vars(&self) -> List[(string, string)]
```

Returns the current name/value pairs; the compatibility default reads names then get.

## `Sys`

```hd
pub trait Sys:
    fn os(&self) -> Result[string, HostError]
    fn arch(&self) -> Result[string, HostError]
    fn hostname(&self) -> Result[string, HostError]
    fn cpu_count(&self) -> Result[u32, HostError]
    fn current_dir(&self) -> Result[Path, HostError]
    fn current_exe(&self) -> Result[Path, HostError]
    fn absolute(&self, path: Path) -> Result[Path, HostError]
```

The capability to read system facts and locations: operating system, architecture, host name, CPU count and directories.

Most code calls the free functions such as `std.host.current_dir` and `std.host.home_dir`. In a
test, install `std.host.ScriptedSys`.


## `env`

```hd
pub fn env(name: string) -> string? $ Env
```

Returns the value of the variable `name`, or `.None` when it is not set.

### Examples

```hd
use std.host.{Env, ScriptedEnv, env}

let values: Map[string, string] = {"EDITOR": "ed"}
$.with(Env=ScriptedEnv::new(values)):
    assert_equal(env("EDITOR"), .Some("ed"))
    assert_equal(env("NOPE"), .None)
```

## `vars`

```hd
pub fn vars() -> List[(string, string)] $ Env
```

Returns the current name and value pairs as a list.

### Examples

```hd
use std.host.{Env, ScriptedEnv, vars}

let values: Map[string, string] = {"A": "1"}
$.with(Env=ScriptedEnv::new(values)):
    assert_equal(vars().len(), 1)
```

## `env_as`

```hd
pub fn env_as[T < Parse[Error = E], E < Display](name: string) -> Result[T?, HostError] $ Env
```

Returns the variable `name` read as a `T`, such as a number or bool.

Name the type: `env_as::[u16]("PORT")`. An unset variable is `.Ok(.None)`.

### Errors

Returns `HostError.InvalidValue` naming the variable when its text does not
read as a `T`.

### Examples

```hd
use std.host.{Env, ScriptedEnv, env_as}

let values: Map[string, string] = {"PORT": "8080", "DEBUG": "maybe"}
$.with(Env=ScriptedEnv::new(values)):
    assert_equal(env_as::[u16]("PORT"), .Ok(.Some(8080)))
    assert_equal(env_as::[u16]("UNSET"), .Ok(.None))
    assert(env_as::[bool]("DEBUG").is_err())
```

## `env_decode`

```hd
pub fn env_decode[T < Deserialize](prefix: string = "") -> Result[T, HostError] $ Env
```

Reads a record from its environment variables.

Each field of a struct that derives `std.encoding.Deserialize` is read from a variable
named after it, in capitals, with `prefix` in front: for a field `port` and
prefix `APP_`, the variable `APP_PORT`. Use it to load configuration in one
call.

### Errors

Returns `HostError.Missing` for a required variable that is unset, and
`InvalidValue` for one that does not read as its field's type.

### Examples

```hd
use std.encoding.Deserialize
use std.host.{Env, HostError, ScriptedEnv, env_decode}

@derive(Deserialize, Debug, Eq)
struct Settings:
    host: string
    port: u16 = 8080
    regions: List[string]

let values: Map[string, string] = {"APP_HOST": "example.com", "APP_REGIONS": "eu,us"}
$.with(Env=ScriptedEnv::new(values)):
    assert_equal(
        env_decode::[Settings]("APP_"),
        .Ok(Settings { host: "example.com", port: 8080, regions: ["eu", "us"] }),
    )
    assert_equal(env_decode::[Settings]("OTHER_"), .Err(HostError.Missing("OTHER_HOST")))
```

## `current_dir`

```hd
pub fn current_dir() -> Result[Path, HostError] $ Sys
```

Returns the program's working directory.

### Errors

Returns a `std.host.HostError` when the host cannot say.

### Examples

```hd
use std.host.{ScriptedSys, Sys, current_dir}
use std.path.Path

let facts: Map[string, string] = {"current_dir": "/work"}
$.with(Sys=ScriptedSys::new(facts)):
    assert_equal(current_dir(), .Ok(Path("/work")))
```

## `current_exe`

```hd
pub fn current_exe() -> Result[Path, HostError] $ Sys
```

Returns the path of the `hd` launcher, not a module path.


## `home_dir`

```hd
pub fn home_dir() -> Result[Path?, HostError] $ Env + Sys
```

Returns the user's home directory, or `.None` when there is none.


## `config_dir`

```hd
pub fn config_dir() -> Result[Path?, HostError] $ Env + Sys
```

Returns the user's configuration directory, without creating it.


## `cache_dir`

```hd
pub fn cache_dir() -> Result[Path?, HostError] $ Env + Sys
```

Returns the user's cache directory, without creating it.


## `temp_dir`

```hd
pub fn temp_dir() -> Path $ Env
```

Returns the directory for temporary files, read from the environment,
without creating or checking it.

It is `TMPDIR` on Unix, falling back to `/tmp`; on Windows `TMP`, `TEMP` or
`USERPROFILE`. For a directory owned by one test, use
`std.testing.temp_dir`.

### Examples

```hd
use std.host.{Env, ScriptedEnv, temp_dir}
use std.path.Path

let values: Map[string, string] = {"TMPDIR": "/scratch"}
$.with(Env=ScriptedEnv::new(values)):
    assert_equal(temp_dir(), Path("/scratch"))
```

## `split_paths`

```hd
pub fn split_paths(text: string) -> SplitPaths
```

Returns the entries of a `PATH`-style `text`, split by the platform's
separator and quoting rules.

Empty entries are kept.

### Examples

```hd
use std.host.split_paths
use std.path.Path

parts := split_paths("/bin:/usr/bin").collect::[List[Path]]()
assert_equal(parts.len(), 2)
```

## `join_paths`

```hd
pub fn join_paths[I < Iterable[Path]](paths: I) -> Result[string, HostError]
```

Joins path entries into a `PATH`-style string with the platform's separator.

### Errors

Returns a `std.host.HostError` when an entry cannot be represented, such as one that
contains the separator.

### Examples

```hd
use std.host.{join_paths, split_paths}
use std.path.Path

parts := split_paths("/bin:/usr/bin").collect::[List[Path]]()
assert_equal(join_paths(parts), .Ok("/bin:/usr/bin"))
```
