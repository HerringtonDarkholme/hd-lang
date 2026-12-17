# Module `std.host`

The host: the capabilities `Env`, `Sys` and `Signals`, their helpers, and test providers.

## Structs

- [`ScriptedSignals`](#ScriptedSignals): The deterministic Signals provider: each kind has its own scripted supply.
- [`ScriptedEnv`](#ScriptedEnv): The deterministic `Env` provider: a fixed map of variables, with no host access.
- [`ScriptedSys`](#ScriptedSys): The deterministic Sys provider: mapped facts and lexical absolute resolution.
- [`SplitPaths`](#SplitPaths): The lazy cursor over a PATH string, retaining empty entries.

## Enums

- [`Signal`](#Signal): A portable operating-system notification.
- [`HostError`](#HostError): Why a host read failed, including a variable that could not be parsed.

## Traits

- [`Signals`](#Signals): The host capability to await the next notification of one kind.
- [`Env`](#Env): The host capability to read the process's environment variables.
- [`Sys`](#Sys): The host capability to read system facts and instance locations.

## Functions

- [`env`](#env): The value of the environment variable `name`, in `.Some`, or `.None` when it is not set.
- [`vars`](#vars): Returns the covering provider's current environment pairs as an owned list.
- [`env_as`](#env_as): The value of the environment variable `name` read as a `T`: `.None` when unset, an error naming the variable when unreadable.
- [`env_decode`](#env_decode): Reads a record from its declared environment variables through Deserialize.
- [`current_dir`](#current_dir): Returns the guest instance's logical working directory.
- [`current_exe`](#current_exe): Returns the native hd launcher's path, rather than a Node or guest module path.
- [`home_dir`](#home_dir): Returns the user home directory selected by the covering Env and Sys providers.
- [`config_dir`](#config_dir): Returns the user configuration root without creating it.
- [`cache_dir`](#cache_dir): Returns the user cache root without creating it.
- [`temp_dir`](#temp_dir): Returns the directory for temporary files, read from the environment, without creating or checking it.
- [`split_paths`](#split_paths): Splits PATH using the runtime platform's delimiter and quoting rules.
- [`join_paths`](#join_paths): Joins PATH entries, reporting components that cannot be represented.

<a id="Signal"></a>
## `Signal`

```hd
pub enum Signal:
    Interrupt
    Terminate
    Hangup
```

A portable operating-system notification.
See [std-host.signal.decl](spec/std/host.md#r-std-host.signal.decl).

<a id="Signals"></a>
## `Signals`

```hd
pub trait Signals:
    fn wait!(&self, kind: Signal) -> void
```

The host capability to await the next notification of one kind.
See [std-host.signals.decl](spec/std/host.md#r-std-host.signals.decl).

<a id="ScriptedSignals"></a>
## `ScriptedSignals`

```hd
pub struct ScriptedSignals:
    # private fields omitted
```

The deterministic Signals provider: each kind has its own scripted supply.
See [std-host.signals.scripted](spec/std/host.md#r-std-host.signals.scripted).

<a id="ScriptedSignals.new"></a>
### `ScriptedSignals.new`

```hd
pub fn new(script: List[Signal]) -> *mut ScriptedSignals
```

Returns a provider that consumes the supplied signals by requested kind.
See [std-host.signals.scripted](spec/std/host.md#r-std-host.signals.scripted).

<a id="Env"></a>
## `Env`

```hd
pub trait Env:
    fn get(&self, name: string) -> string?
    fn names(&self) -> List[string]
    fn vars(&self) -> List[(string, string)]
```

The host capability to read the process's environment variables.
See [std-host.env.decl](spec/std/host.md#r-std-host.env.decl).

<a id="Env.vars"></a>
### `Env.vars`

```hd
fn vars(&self) -> List[(string, string)]
```

Returns the current name/value pairs; the compatibility default reads names then get.
See [std-host.env.vars-default](spec/std/host.md#r-std-host.env.vars-default).

<a id="env"></a>
## `env`

```hd
pub fn env(name: string) -> string? $ Env
```

The value of the environment variable `name`, in `.Some`, or `.None` when it is not set.
See [std-host.env.helper](spec/std/host.md#r-std-host.env.helper).

<a id="vars"></a>
## `vars`

```hd
pub fn vars() -> List[(string, string)] $ Env
```

Returns the covering provider's current environment pairs as an owned list.
See [std-host.env.vars-helper](spec/std/host.md#r-std-host.env.vars-helper).

<a id="env_as"></a>
## `env_as`

```hd
pub fn env_as[T < Parse[Error = E], E < Display](name: string) -> Result[T?, HostError] $ Env
```

The value of the environment variable `name` read as a `T`: `.None` when unset, an error naming the variable when unreadable.
See [std-host.env-as.shared-error-signature](spec/std/host.md#r-std-host.env-as.shared-error-signature).

<a id="env_decode"></a>
## `env_decode`

```hd
pub fn env_decode[T < Deserialize](prefix: string = "") -> Result[T, HostError] $ Env
```

Reads a record from its declared environment variables through Deserialize.
See [std-host.env-decode.prefix-decl](spec/std/host.md#r-std-host.env-decode.prefix-decl).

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
See [std-host.error.typed-env-decl](spec/std/host.md#r-std-host.error.typed-env-decl).

<a id="ScriptedEnv"></a>
## `ScriptedEnv`

```hd
pub struct ScriptedEnv:
    # private fields omitted
```

The deterministic `Env` provider: a fixed map of variables, with no host access.
See [std-host.map-env.decl](spec/std/host.md#r-std-host.map-env.decl).

<a id="ScriptedEnv.new"></a>
### `ScriptedEnv.new`

```hd
pub fn new(values: Map[string, string]) -> ScriptedEnv
```

Returns the provider that answers from `values`.
See [std-host.map-env.new](spec/std/host.md#r-std-host.map-env.new).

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
See [std-host.sys.absolute-decl](spec/std/host.md#r-std-host.sys.absolute-decl).

<a id="current_dir"></a>
## `current_dir`

```hd
pub fn current_dir() -> Result[Path, HostError] $ Sys
```

Returns the guest instance's logical working directory.
See [std-host.locations.current-dir](spec/std/host.md#r-std-host.locations.current-dir).

<a id="current_exe"></a>
## `current_exe`

```hd
pub fn current_exe() -> Result[Path, HostError] $ Sys
```

Returns the native hd launcher's path, rather than a Node or guest module path.
See [std-host.locations.current-exe](spec/std/host.md#r-std-host.locations.current-exe).

<a id="home_dir"></a>
## `home_dir`

```hd
pub fn home_dir() -> Result[Path?, HostError] $ Env + Sys
```

Returns the user home directory selected by the covering Env and Sys providers.
See [std-host.user-dir.home](spec/std/host.md#r-std-host.user-dir.home).

<a id="config_dir"></a>
## `config_dir`

```hd
pub fn config_dir() -> Result[Path?, HostError] $ Env + Sys
```

Returns the user configuration root without creating it.
See [std-host.user-dir.config](spec/std/host.md#r-std-host.user-dir.config).

<a id="cache_dir"></a>
## `cache_dir`

```hd
pub fn cache_dir() -> Result[Path?, HostError] $ Env + Sys
```

Returns the user cache root without creating it.
See [std-host.user-dir.cache](spec/std/host.md#r-std-host.user-dir.cache).

<a id="temp_dir"></a>
## `temp_dir`

```hd
pub fn temp_dir() -> Path $ Env
```

Returns the directory for temporary files, read from the environment, without creating or checking it.
Example: with `TMPDIR=/scratch` it is `Path("/scratch")`; with `TMPDIR` unset or empty, `Path("/tmp")`.
See [std-host.temp-dir.decl](spec/std/host.md#r-std-host.temp-dir.decl).

<a id="ScriptedSys"></a>
## `ScriptedSys`

```hd
pub struct ScriptedSys:
    # private fields omitted
```

The deterministic Sys provider: mapped facts and lexical absolute resolution.
See [std-host.sys.map.decl](spec/std/host.md#r-std-host.sys.map.decl).

<a id="ScriptedSys.new"></a>
### `ScriptedSys.new`

```hd
pub fn new(values: Map[string, string]) -> ScriptedSys
```

Returns the provider whose fact and location getters read their matching method-name keys.
See [std-host.sys.map.reads](spec/std/host.md#r-std-host.sys.map.reads).

<a id="SplitPaths"></a>
## `SplitPaths`

```hd
pub struct SplitPaths:
    # private fields omitted
```

The lazy cursor over a PATH string, retaining empty entries.
See [std-host.paths.split](spec/std/host.md#r-std-host.paths.split).

<a id="split_paths"></a>
## `split_paths`

```hd
pub fn split_paths(text: string) -> SplitPaths
```

Splits PATH using the runtime platform's delimiter and quoting rules.
See [std-host.paths.split](spec/std/host.md#r-std-host.paths.split).

<a id="join_paths"></a>
## `join_paths`

```hd
pub fn join_paths[I < Iterable[Path]](paths: I) -> Result[string, HostError]
```

Joins PATH entries, reporting components that cannot be represented.
See [std-host.paths.join](spec/std/host.md#r-std-host.paths.join).

Reference: [std.host](spec/std/host.md)
