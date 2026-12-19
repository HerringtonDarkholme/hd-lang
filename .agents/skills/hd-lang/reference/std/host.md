# Module `std.host`

The host: the capabilities `Env`, `Sys` and `Signals`, their helpers, and test providers.

<a id="ScriptedSignals"></a>
## `ScriptedSignals`

```hd
pub struct ScriptedSignals:
    # private fields omitted
```

The deterministic Signals provider: each kind has its own scripted supply.

`impl ScriptedSignals`

<h3 id="ScriptedSignals.new"><code>pub fn new(script: List[Signal]) -&gt; *mut ScriptedSignals</code></h3>

Returns a provider that consumes the supplied signals by requested kind.

<a id="ScriptedEnv"></a>
## `ScriptedEnv`

```hd
pub struct ScriptedEnv:
    # private fields omitted
```

The deterministic `Env` provider: a fixed map of variables, with no host access.

`impl ScriptedEnv`

<h3 id="ScriptedEnv.new"><code>pub fn new(values: Map[string, string]) -&gt; ScriptedEnv</code></h3>

Returns the provider that answers from `values`.

<a id="ScriptedSys"></a>
## `ScriptedSys`

```hd
pub struct ScriptedSys:
    # private fields omitted
```

The deterministic Sys provider: mapped facts and lexical absolute resolution.

`impl ScriptedSys`

<h3 id="ScriptedSys.new"><code>pub fn new(values: Map[string, string]) -&gt; ScriptedSys</code></h3>

Returns the provider whose fact and location getters read their matching method-name keys.

<a id="SplitPaths"></a>
## `SplitPaths`

```hd
pub struct SplitPaths:
    # private fields omitted
```

The lazy cursor over a PATH string, retaining empty entries.

<a id="Signal"></a>
## `Signal`

```hd
pub enum Signal:
    Interrupt
    Terminate
    Hangup
```

A portable operating-system notification.

<a id="HostError"></a>
## `HostError`

```hd
pub enum HostError:
    NotGranted(subject: string)
    Unsupported(name: string)
    Other(message: string)
    InvalidValue(name: string, reason: string)
    Missing(name: string)
```

Why a host read failed, including a variable that could not be parsed.

<a id="Signals"></a>
## `Signals`

```hd
pub trait Signals:
    fn wait!(&self, kind: Signal) -> void
```

The host capability to await the next notification of one kind.

<a id="Env"></a>
## `Env`

```hd
pub trait Env:
    fn get(&self, name: string) -> string?
    fn names(&self) -> List[string]
    fn vars(&self) -> List[(string, string)]
```

The host capability to read the process's environment variables.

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

The host capability to read system facts and instance locations.

<a id="env"></a>
## `env`

```hd
pub fn env(name: string) -> string? $ Env
```

The value of the environment variable `name`, in `.Some`, or `.None` when it is not set.

<a id="vars"></a>
## `vars`

```hd
pub fn vars() -> List[(string, string)] $ Env
```

Returns the covering provider's current environment pairs as an owned list.

<a id="env_as"></a>
## `env_as`

```hd
pub fn env_as[T < Parse[Error = E], E < Display](name: string) -> Result[T?, HostError] $ Env
```

The value of the environment variable `name` read as a `T`: `.None` when unset, an error naming the variable when unreadable.

<a id="env_decode"></a>
## `env_decode`

```hd
pub fn env_decode[T < Deserialize](prefix: string = "") -> Result[T, HostError] $ Env
```

Reads a record from its declared environment variables through Deserialize.

<a id="current_dir"></a>
## `current_dir`

```hd
pub fn current_dir() -> Result[Path, HostError] $ Sys
```

Returns the guest instance's logical working directory.

<a id="current_exe"></a>
## `current_exe`

```hd
pub fn current_exe() -> Result[Path, HostError] $ Sys
```

Returns the native hd launcher's path, rather than a Node or guest module path.

<a id="home_dir"></a>
## `home_dir`

```hd
pub fn home_dir() -> Result[Path?, HostError] $ Env + Sys
```

Returns the user home directory selected by the covering Env and Sys providers.

<a id="config_dir"></a>
## `config_dir`

```hd
pub fn config_dir() -> Result[Path?, HostError] $ Env + Sys
```

Returns the user configuration root without creating it.

<a id="cache_dir"></a>
## `cache_dir`

```hd
pub fn cache_dir() -> Result[Path?, HostError] $ Env + Sys
```

Returns the user cache root without creating it.

<a id="temp_dir"></a>
## `temp_dir`

```hd
pub fn temp_dir() -> Path $ Env
```

Returns the directory for temporary files, read from the environment, without creating or checking it.
Example: with `TMPDIR=/scratch` it is `Path("/scratch")`; with `TMPDIR` unset or empty, `Path("/tmp")`.

<a id="split_paths"></a>
## `split_paths`

```hd
pub fn split_paths(text: string) -> SplitPaths
```

Splits PATH using the runtime platform's delimiter and quoting rules.

<a id="join_paths"></a>
## `join_paths`

```hd
pub fn join_paths[I < Iterable[Path]](paths: I) -> Result[string, HostError]
```

Joins PATH entries, reporting components that cannot be represented.

Reference: [std.host](https://herringtondarkholme.github.io/hd-lang/std/host.html)
