# Module `std.host`

The host around the program: environment variables, system facts,
directories and signals.

[`Env`] reads environment variables: `env("HOME")`, `env_as::[i32]("PORT")` to
parse one, and [`env_decode`] to read a whole record from variables with a
prefix. [`Sys`] answers system facts and locations: the current directory, the
home, config and cache directories, the operating system and CPU count.
[`Signals`] waits for an interrupt, terminate or hangup. [`split_paths`] and
[`join_paths`] handle `PATH`-style lists with the platform's separator. Each
is a capability, so a function that reads the environment declares `$ Env`.

Most programs need [`env`] and [`env_as`], and `Signals` for a server that shuts
down cleanly.

A program run by `hd` gets the real host. In a test, install [`ScriptedEnv`],
[`ScriptedSys`] or [`ScriptedSignals`].

## Examples

```hd
use std.host.{Env, ScriptedEnv, env, env_as}

let values: Map[string, string] = {"HOME": "/home/ada", "PORT": "8080"}
$.with(Env=ScriptedEnv::new(values)):
    assert_equal(env("HOME"), .Some("/home/ada"))
    assert_equal(env_as::[i32]("PORT"), .Ok(.Some(8080)))
    assert_equal(env("MISSING"), .None)
```

<a id="ScriptedSignals"></a>
## `ScriptedSignals`

```hd
pub struct ScriptedSignals:
    # private fields omitted
```

The test [`Signals`] provider: each kind has its own scripted supply.

A wait for a kind with none left suspends until cancelled.


`impl ScriptedSignals`

<h3 id="ScriptedSignals.new"><code>pub fn new(script: List[Signal]) -&gt; *mut ScriptedSignals</code></h3>

Returns a provider that answers the listed signals, by kind.


<a id="ScriptedEnv"></a>
## `ScriptedEnv`

```hd
pub struct ScriptedEnv:
    # private fields omitted
```

The test [`Env`] provider: a fixed map of variables, with no access to the host.


`impl ScriptedEnv`

<h3 id="ScriptedEnv.new"><code>pub fn new(values: Map[string, string]) -&gt; ScriptedEnv</code></h3>

Returns the provider that answers from `values`.


<a id="ScriptedSys"></a>
## `ScriptedSys`

```hd
pub struct ScriptedSys:
    # private fields omitted
```

The test [`Sys`] provider: facts read from a map, and paths resolved lexically.

Each fact is the map entry named for its method: [`Sys.os`], [`Sys.arch`], [`Sys.hostname`],
[`Sys.cpu_count`], [`current_dir`], and so on.


`impl ScriptedSys`

<h3 id="ScriptedSys.new"><code>pub fn new(values: Map[string, string]) -&gt; ScriptedSys</code></h3>

Returns the provider whose getters read their matching method-name keys.


<a id="SplitPaths"></a>
## `SplitPaths`

```hd
pub struct SplitPaths:
    # private fields omitted
```

The lazy iterator that [`split_paths`] returns, of the entries of a `PATH` string.


<a id="Signal"></a>
## `Signal`

```hd
pub enum Signal:
    Interrupt
    Terminate
    Hangup
```

A portable operating-system notification: `Interrupt` (Ctrl-C), `Terminate` or `Hangup`.


<a id="HostError"></a>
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


<a id="Signals"></a>
## `Signals`

```hd
pub trait Signals:
    fn wait!(&self, kind: Signal) -> void
```

The capability to wait for the next notification of one kind.

`wait!(kind)` suspends the task until that signal arrives. Use it to shut a
server down cleanly. In a test, install [`ScriptedSignals`].

### Examples

```hd
use std.host.{ScriptedSignals, Signals}

fn wait_for_interrupt!() -> void:
    $.use(Signals).wait!(.Interrupt)

$.with(Signals=ScriptedSignals::new([.Interrupt])):
    wait_for_interrupt!()
```

<h3 id="Signals.wait"><code>fn wait!(&amp;self, kind: Signal) -&gt; void</code></h3>

<a id="Env"></a>
## `Env`

```hd
pub trait Env:
    fn get(&self, name: string) -> string?
    fn names(&self) -> List[string]
    fn vars(&self) -> List[(string, string)]
```

The capability to read the process's environment variables.

Most code uses [`env`], [`env_as`] or [`vars`]. In a test, install [`ScriptedEnv`].


<h3 id="Env.get"><code>fn get(&amp;self, name: string) -&gt; string?</code></h3>

<h3 id="Env.names"><code>fn names(&amp;self) -&gt; List[string]</code></h3>

<h3 id="Env.vars"><code>fn vars(&amp;self) -&gt; List[(string, string)]</code></h3>

Returns the current name/value pairs; the compatibility default reads names then get.

<a id="Sys"></a>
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

Most code calls the free functions such as [`current_dir`] and [`home_dir`]. In a
test, install [`ScriptedSys`].


<h3 id="Sys.os"><code>fn os(&amp;self) -&gt; Result[string, HostError]</code></h3>

<h3 id="Sys.arch"><code>fn arch(&amp;self) -&gt; Result[string, HostError]</code></h3>

<h3 id="Sys.hostname"><code>fn hostname(&amp;self) -&gt; Result[string, HostError]</code></h3>

<h3 id="Sys.cpu_count"><code>fn cpu_count(&amp;self) -&gt; Result[u32, HostError]</code></h3>

<h3 id="Sys.current_dir"><code>fn current_dir(&amp;self) -&gt; Result[Path, HostError]</code></h3>

<h3 id="Sys.current_exe"><code>fn current_exe(&amp;self) -&gt; Result[Path, HostError]</code></h3>

<h3 id="Sys.absolute"><code>fn absolute(&amp;self, path: Path) -&gt; Result[Path, HostError]</code></h3>

<a id="env"></a>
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

<a id="vars"></a>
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

<a id="env_as"></a>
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

<a id="env_decode"></a>
## `env_decode`

```hd
pub fn env_decode[T < Deserialize](prefix: string = "") -> Result[T, HostError] $ Env
```

Reads a record from its environment variables.

Each field of a struct that derives [`Deserialize`] is read from a variable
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

<a id="current_dir"></a>
## `current_dir`

```hd
pub fn current_dir() -> Result[Path, HostError] $ Sys
```

Returns the program's working directory.

### Errors

Returns a [`HostError`] when the host cannot say.

### Examples

```hd
use std.host.{ScriptedSys, Sys, current_dir}
use std.path.Path

let facts: Map[string, string] = {"current_dir": "/work"}
$.with(Sys=ScriptedSys::new(facts)):
    assert_equal(current_dir(), .Ok(Path("/work")))
```

<a id="current_exe"></a>
## `current_exe`

```hd
pub fn current_exe() -> Result[Path, HostError] $ Sys
```

Returns the path of the `hd` launcher, not a module path.


<a id="home_dir"></a>
## `home_dir`

```hd
pub fn home_dir() -> Result[Path?, HostError] $ Env + Sys
```

Returns the user's home directory, or `.None` when there is none.


<a id="config_dir"></a>
## `config_dir`

```hd
pub fn config_dir() -> Result[Path?, HostError] $ Env + Sys
```

Returns the user's configuration directory, without creating it.


<a id="cache_dir"></a>
## `cache_dir`

```hd
pub fn cache_dir() -> Result[Path?, HostError] $ Env + Sys
```

Returns the user's cache directory, without creating it.


<a id="temp_dir"></a>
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

<a id="split_paths"></a>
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

<a id="join_paths"></a>
## `join_paths`

```hd
pub fn join_paths[I < Iterable[Path]](paths: I) -> Result[string, HostError]
```

Joins path entries into a `PATH`-style string with the platform's separator.

### Errors

Returns a [`HostError`] when an entry cannot be represented, such as one that
contains the separator.

### Examples

```hd
use std.host.{join_paths, split_paths}
use std.path.Path

parts := split_paths("/bin:/usr/bin").collect::[List[Path]]()
assert_equal(join_paths(parts), .Ok("/bin:/usr/bin"))
```

Reference: [std.host](https://herringtondarkholme.github.io/hd-lang/std/host.html)
