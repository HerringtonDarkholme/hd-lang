# Host

Status: standard library specification draft.

This chapter defines `std.host`, which `lib/std` writes in ordinary hd
over the language tier:

- the host capability traits `Env` and `Sys`;
- the helpers `env`, `env_as`, and `env_decode`, and the shared `HostError`;
- `ScriptedEnv` and `ScriptedSys`, their deterministic providers;
- what every host operation does while it waits, when it is cancelled,
  and with the data it holds.

Which provider a command binds for each trait is CLI tier
([Host Capabilities](../cli/command-line.md#host-capabilities)). The
program's arguments, `Args`, are read in `std.cli`
([Program Arguments](cli.md#program-arguments)).

## Environment

`Env` reads environment variables:

```text type-fragment
pub trait Env:
    fn get(&self, name: string) -> string?
    fn names(&self) -> List[string]
```

1. r[std-host.env.decl] `std.host` declares the host capability trait `Env` with the methods above. Code imports it, as in `use std.host.Env`.
2. r[std-host.env.get] `get(name)` returns the value of the variable `name`, or `.None` when it is not set.
3. r[std-host.env.names] `names` returns the name of every set variable, each once.
4. r[std-host.env.helper] `std.host` declares `pub fn env(name: string) -> string? $ Env`, which returns `get(name)` of the `Env` provider that covers the call.
5. r[std-host.env.vars-method] `Env.vars(&self) -> List[(string, string)]` returns an owned list of the provider's current names and values.
6. r[std-host.env.vars-default] The default implementation visits `names()` in order and calls `get` once per name, omitting a name whose value is `.None`.
7. r[std-host.env.vars-helper] `std.host.vars() -> List[(string, string)] $ Env` returns `vars()` of the covering provider.
8. r[std-host.env.vars-granted] A host snapshot includes only variables covered by its `Env` grant, including effective child-environment edits; its order is unspecified.
9. r[std-host.env.vars-scripted] `ScriptedEnv.vars` returns its map's pairs in map iteration order; an empty map produces an empty list.

> **Note.** Under an `Env` grant, the default profile's `get` returns
> `.None` for a variable outside the grant, and `names` leaves it out
> ([Environment Grant](../cli/command-line.md#environment-grant)).

### Typed Variables

`env_as` reads a variable as any type that implements
[`Parse`](text.md#parsing-text):

```text complete std/host/environment/host-env-as.hd
use std.host.{Env, HostError, env_as}

fn workers() -> Result[usize, HostError] $ Env:
    .Ok(env_as::[usize]("WORKERS")?.unwrap_or(4))
```

```text type-fragment
pub enum HostError:
    NotGranted(subject: string)
    Unsupported(name: string)
    Other(message: string)
    InvalidValue(name: string, reason: string)
    Missing(name: string)
```

1. r[std-host.env-as.shared-error-signature] `std.host` declares `pub fn env_as[T < Parse[Error = E], E < Display](name: string) -> Result[T?, HostError] $ Env`. The call names the type, as in `env_as::[usize]("WORKERS")`.
2. r[std-host.env-as.unset] When `env(name)` is `.None`, `env_as` returns `.Ok(.None)`.
3. r[std-host.env-as.present] When `env(name)` is `.Some(text)` and `T::parse(text)` returns `.Ok(value)`, `env_as` returns `.Ok(.Some(value))`.
4. r[std-host.env-as.invalid-host-error] When `T::parse(text)` returns `.Err(error)`, `env_as` returns `.Err(HostError.InvalidValue(name, reason))`. The host error uses the `Display` text of `error` as `reason`.
5. r[std-host.error.typed-env-decl] `std.host` declares `HostError` with the five variants above.
6. r[std-host.env-as.plain] `env_as` is a plain call, like `env`.
7. r[std-host.error.traits] `HostError` implements `Eq`, `Debug`, `Display`, and `Error`.
8. r[std-host.error.invalid-value-display] `InvalidValue(name, reason)` displays `invalid value for NAME: REASON`.
9. r[std-host.error.not-granted-display] `NotGranted(subject)` displays `sys access to SUBJECT is not granted`.
10. r[std-host.error.unsupported-display] `Unsupported(name)` displays `sys access to NAME is not supported`.
11. r[std-host.error.other-display] `Other(message)` displays `message` unchanged.

> **Why.** An unset variable is normal, so it gives `.Ok(.None)`.
> Go's `os.LookupEnv` also distinguishes an unset variable from an empty one.
> A malformed value deserves a diagnostic naming the variable, just as `strconv` errors name the text.

### Typed Records

`env_decode` reads a record through the existing
[`Deserialize`](serde.md#reading) protocol.

```text complete std/host/environment/env-decode-record.hd
use std.host.{Env, HostError, env_decode}
use std.encoding.Deserialize

@derive(Deserialize)
struct Config:
    listen_port: u16 = 8080
    optional_label: string?

fn config() -> Result[Config, HostError] $ Env:
    env_decode::[Config](prefix="APP_")
```

1. r[std-host.env-decode.prefix-decl] `std.host` declares `pub fn env_decode[T < Deserialize](prefix: string = "") -> Result[T, HostError] $ Env`.
2. r[std-host.env-decode.record-root] The root value must be a struct with named fields.
3. r[std-host.env-decode.root-error] A non-record root returns `HostError.Other("env_decode needs a struct with named fields")`.
4. r[std-host.env-decode.prefixed-field-name] Each field's environment name is `prefix` followed by its source name converted to uppercase, so `total_cents` reads `TOTAL_CENTS`.
5. r[std-host.env-decode.names-independent] Environment names are independent of serde's document-name facts.
6. r[std-host.env-decode.declared-reads] Decoding reads only the fields' selected names through `Env.get`, without calling `Env.names`.
7. r[std-host.env-decode.unset-null] An unset variable is an absent, null value to the deserializer.
8. r[std-host.env-decode.optional] Without a declared default, an unset variable for an optional field becomes `.None`.
9. r[std-host.env-decode.default] A field whose variable is unset uses its declared default when one is present.
10. r[std-host.env-decode.missing] An absent required field without a declared default returns `HostError.Missing(name)`, including when the field is a list.
11. r[std-host.env-decode.scalar] Scalar text is read through the deserializer's `bool`, `int`, `uint`, `float`, and `text` methods.
12. r[std-host.env-decode.list-separator] A list field splits its variable's text on commas.
13. r[std-host.env-decode.list-no-trim] Splitting a list does not trim its items.
14. r[std-host.env-decode.list-empty] An explicitly empty variable for a list decodes as `[]`.
15. r[std-host.env-decode.invalid-value] A refused variable value returns `HostError.InvalidValue(name, reason)`, naming the variable and the refusal reason.
16. r[std-host.env-decode.custom-deserialize] A field's custom `Deserialize` implementation reads through the same environment deserializer.
17. r[std-host.env-decode.plain] `env_decode` is a plain call.
18. r[std-host.error.missing-display] `Missing(name)` displays `missing environment variable NAME`.

For example, `port` reads `PORT` by default and `APP_PORT` with `prefix="APP_"`.

> **Why.** Environment and document formats share typed deserialization,
> while a call-scoped prefix keeps environment naming independent of document metadata.

## Plain Reads

1. r[std-host.plain-reads] Every method of `Env`, and the helper `env`, are plain calls, not bang calls.

```text complete std/host/plain-reads/host-args-env.hd
use std.host.{Env, env}
use std.cli.{Args, args}

fn greeting() -> string $ Args + Env:
    let names = args()
    match env("GREETING"):
        .Some(word) => "${word}, ${names.len()}"
        .None => "hello"
```

> **Why.** An argument or environment read returns a value the host
> already holds, so it needs no driver. Replay records it at the
> boundary either way.

## Map Providers

`ScriptedEnv` is the deterministic provider of `Env`. A test supplies it
with `$.with`, here beside `std.cli`'s
[`ScriptedArgs`](cli.md#r-std-cli.scripted-args.decl):

```text complete std/host/map-providers/map-args-env.hd
use std.host.{Env, ScriptedEnv, env}
use std.cli.{Args, ScriptedArgs, args}
fn greeting() -> string $ Args + Env:
    match env("GREETING"):
        .Some(word) => "${word}, ${args().len()}"
        .None => "hello"

tests:
    use std.testing.assert_equal

    it("greets from fixed input"):
        given := ScriptedArgs::new("tool", ["a", "b"])
        vars := box(ScriptedEnv::new({"GREETING": "hi", "HOME": "/home/me"}))
        $.with(Args=given, Env=vars):
            assert_equal(greeting(), "hi, 2", reason="one variable, two arguments")
        assert_equal(vars.names().sorted(), ["GREETING", "HOME"], reason="both keys")
```

1. r[std-host.map-env.decl] `std.host` declares `ScriptedEnv`, which implements `Env`, with private fields. Code imports it, as in `use std.host.ScriptedEnv`.
2. r[std-host.map-env.new] `ScriptedEnv::new(values: Map[string, string]) -> ScriptedEnv` returns a provider whose `get(name)` returns the value of the key `name` in `values`, or `.None` when there is no such key.
3. r[std-host.map-env.names.order] `names` on a `ScriptedEnv` returns the keys of `values` in the map's [iteration order](../lang/04-type-system.md#r-types.map.order.deterministic).
4. r[std-host.map.no-host] `ScriptedEnv` never reads the host's environment.

> **Why.** A test states every argument and variable that the code under
> test reads, so nothing leaks in from the machine that runs it. Effect's
> `ConfigProvider.fromMap` serves tests the same way.

## System Reads

`Sys` reads system facts and instance locations, like Go's runtime facts
and Rust's `current_dir` and `current_exe`:

```text type-fragment
pub trait Sys:
    fn os(&self) -> Result[string, HostError]
    fn arch(&self) -> Result[string, HostError]
    fn hostname(&self) -> Result[string, HostError]
    fn cpu_count(&self) -> Result[u32, HostError]
    fn current_dir(&self) -> Result[Path, HostError]:
        .Err(.Unsupported("current_dir"))
    fn current_exe(&self) -> Result[Path, HostError]:
        .Err(.Unsupported("current_exe"))
    fn absolute(&self, path: Path) -> Result[Path, HostError]:
        .Err(.Unsupported("absolute"))
```

1. r[std-host.sys.absolute-decl] `std.host` declares `Sys` with the methods above, including default bodies for its location methods.
2. r[std-host.sys.os] `os` returns the operating system's name in lowercase, such as `linux`, `macos`, or `windows`.
3. r[std-host.sys.arch] `arch` returns the host machine's architecture, such as `x86_64` or `aarch64`.
4. r[std-host.sys.hostname] `hostname` returns the host's name.
5. r[std-host.sys.cpu-count] `cpu_count` returns the number of logical processors that the host offers the program.
6. r[std-host.sys.plain] Every method of `Sys` is a plain call, not a bang call, as the reads of `Env` are by [`std-host.plain-reads`](#r-std-host.plain-reads).
7. r[std-host.sys.not-granted] A method returns `.Err(HostError.NotGranted(subject))` when the program's capability grant does not cover it, with the method's name for `subject`.
8. r[std-host.sys.unsupported] A method returns `.Err(HostError.Unsupported(name))` when the host can't answer it, as a browser can't for `hostname`.
9. r[std-host.locations.current-dir] `current_dir() -> Result[Path, HostError] $ Sys` returns the covering provider's `current_dir()` result.
10. r[std-host.locations.cwd-instance] The host returns the guest instance's logical working directory, including a named test child's directory, without changing process-global cwd.
11. r[std-host.locations.current-exe] `current_exe() -> Result[Path, HostError] $ Sys` returns the covering provider's `current_exe()` result.
12. r[std-host.locations.launcher] The host's executable path names its native hd launcher, rather than Node or the guest's source or Wasm module.
13. r[std-host.locations.no-launcher] A host with no native launcher fact returns `Unsupported("current_exe")` instead of searching PATH or guessing from arguments.
14. r[std-host.locations.authority] Each location method requires its own `Sys` method-name grant, checked before reading the location, and no `Env` or filesystem grant.
15. r[std-host.locations.default] Existing custom `Sys` implementations may omit the location methods; their defaults return `Unsupported` with the method name.
16. r[std-host.locations.cost] Each location read takes work proportional to its returned path, without enumerating files or environment variables or retaining per-call resources.

> **Why.** The grant covers each read by its method's name, as Deno gates
> each `sys` call, so each method returns a `Result`.

17. r[std-host.sys.absolute] `Sys.absolute(path)` resolves a path according to [Absolute Paths](path.md#absolute-paths), using its own `absolute` method-name grant.
18. r[std-host.sys.absolute.grant] The host checks that grant before reading the current directory, validating the input, or invoking the platform operation.
19. r[std-host.sys.absolute.errors] An operating-system resolution failure reports `HostError.Other` with its message.

## Map Sys

`ScriptedSys` is the deterministic `Sys` provider. A test supplies it with
`$.with`:

```text complete std/host/map-sys/map-sys.hd
use std.host.{ScriptedSys, Sys, HostError}
fn platform() -> string $ Sys:
    match $.use(Sys).os():
        .Ok(name) => name
        .Err(_) => "unknown"

tests:
    use std.testing.assert_equal

    it("reads the mapped system"):
        $.with(Sys=ScriptedSys::new({"os": "linux", "cpu_count": "8"})):
            assert_equal(platform(), "linux", reason="the mapped os")
            assert_equal($.use(Sys).cpu_count(), .Ok(8), reason="parsed as a count")
            assert_equal($.use(Sys).hostname(), .Err(HostError.Unsupported("hostname")), reason="not in the map")
```

1. r[std-host.sys.map.decl] `std.host` declares `ScriptedSys`, which implements `Sys`, with private fields. Code imports it, as in `use std.host.ScriptedSys`.
2. r[std-host.sys.map.reads] `ScriptedSys::new(values: Map[string, string]) -> ScriptedSys` returns a provider whose system facts and location getters read their matching method-name keys.
3. r[std-host.sys.map.cpu-count] `cpu_count` reads its value as a decimal `u32`.
4. r[std-host.sys.map.read-missing] A system fact or location getter whose key is missing, or whose value `cpu_count` can't read, returns `.Err(HostError.Unsupported(name))`.
5. r[std-host.sys.map.no-host] A `ScriptedSys` never reads the host system.
6. r[std-host.sys.map.locations] Its location methods wrap their corresponding mapped string in `Path`, preserving the supplied text.

7. r[std-host.sys.absolute.scripted] `ScriptedSys.absolute` resolves lexically from mapped `current_dir`, selecting Windows when mapped `os` is `windows` and POSIX otherwise.
8. r[std-host.sys.absolute.scripted-independent] An absolute input needs no mapped current directory; an input needing an absent base returns `Unsupported("absolute")`.
9. r[std-host.sys.absolute.scripted-drive] A same-drive relative Windows input uses mapped `current_dir`; another drive uses `current_dir:D` for its uppercase drive letter.
10. r[std-host.sys.absolute.scripted-drive-default] When that other-drive mapping is absent, its base is the drive root, such as `D:\`.
11. r[std-host.sys.absolute.scripted-base] A mapped base that is not absolute reports `InvalidValue` naming its key.

## Host Operations

A host operation is a bang method call that the host completes, such as
`send!` on the host's `Http` provider. While one waits, the instance runs
its other tasks:

```hd complete
use std.http.{Http, HttpError, Response, get}
use std.task.join

fn both!(left: string, right: string) -> (Result[Response, HttpError], Result[Response, HttpError]) $ Http:
    join!(get(left), get(right))   # both requests wait at the same time
```

1. r[std-host.op.wait] A bang host method that waits lets the instance run its other tasks until it completes.
2. r[std-host.op.no-order] Independent host operations that complete together have no defined order, so the instance may resume their tasks in any order.
3. r[std-host.op.cancel] Cancelling the suspension of a pending host operation ends that operation. Each trait states what the operation leaves behind, as the table below lists.
4. r[std-host.op.cancel.write] A cancelled host operation that writes may have happened, in whole or in part.

| Trait | A cancelled operation leaves |
| --- | --- |
| `Process` | no child: it and its process group are killed, by [`std-process.cancel`](process.md#r-std-process.cancel) |
| `Http` | no connection: it is closed, by [`std-http.send.cancel.close`](http.md#r-std-http.send.cancel.close) |
| `Net` | the bytes not yet returned, for the next read, by [`std-net.cancel.read`](net.md#r-std-net.cancel.read) |
| `FsWrite` | possibly a partial file, by [`std-fs.cancel.write`](fs.md#r-std-fs.cancel.write) |

> **Why.** A `race!` timeout around a host call is portable only when
> the call lets the timer run. Completions that arrive together may
> reach the instance in one batch, so no program may rely on their order.

See also: [Program Arguments](../cli/command-line.md#program-arguments),
[Entry Arguments](../lang/10-modules.md#entry-arguments).


## Signals

`Signals` lets a program await an operating-system notification, for example
before closing a server's listeners.

```text type-fragment
pub enum Signal:
    Interrupt
    Terminate
    Hangup

pub trait Signals:
    fn wait!(&self, kind: Signal) -> void
```

1. r[std-host.signal.decl] `std.host` declares `Signal` as above, with `Eq` and `Debug`.
2. r[std-host.signal.kinds] `Interrupt`, `Terminate`, and `Hangup` represent SIGINT, SIGTERM, and SIGHUP respectively; `Interrupt` also represents a console Ctrl-C.
3. r[std-host.signals.decl] `std.host` declares the host capability trait `Signals` as above.
4. r[std-host.signals.next] `wait!(kind)` completes on the next notification of `kind` after the wait starts.
5. r[std-host.signals.broadcast] One notification completes every current wait for its kind, without completing waits for other kinds.
6. r[std-host.signals.handled] While a wait owns its kind, a notification of that kind is handled instead of cancelling the entry or taking the default action.
7. r[std-host.signals.release] Completing or cancelling a wait releases its ownership; without another owner, the host's default handling resumes.
8. r[std-host.signals.unavailable] A host without signals does not grant `Signals`; asking for it reports a grant error instead of waiting indefinitely.
9. r[std-host.signals.scripted] `ScriptedSignals::new(script: List[Signal]) -> *mut ScriptedSignals` implements `Signals`, with each wait consuming its kind's next scripted entry and retaining other kinds.
10. r[std-host.signals.exhausted] A scripted wait with no remaining entry of its kind stays pending until cancelled, without reading host signals.


> **Why.** Signal ownership follows [Go's `os/signal`](https://pkg.go.dev/os/signal):
> notification handling is scoped to interested consumers, and releasing the
> final consumer restores ordinary handling.

## User Directories

```hd complete
use std.host.{Env, Sys, HostError, config_dir}
use std.path.Path

fn settings_root() -> Result[Path?, HostError] $ Env + Sys:
    config_dir()
```

1. r[std-host.user-dir.home] `home_dir() -> Result[Path?, HostError] $ Env + Sys` returns the user home directory selected from the covering providers.
2. r[std-host.user-dir.config] `config_dir() -> Result[Path?, HostError] $ Env + Sys` returns the user configuration root selected from the covering providers.
3. r[std-host.user-dir.cache] `cache_dir() -> Result[Path?, HostError] $ Env + Sys` returns the user cache root selected from the covering providers.
4. r[std-host.user-dir.os] Each call first reads `Sys.os()`, propagating its error unchanged.
5. r[std-host.user-dir.home-variable] Home selection reads `USERPROFILE` on `windows` and `HOME` otherwise.
6. r[std-host.user-dir.windows] On `windows`, configuration reads `APPDATA` and cache reads `LOCALAPPDATA`, without home fallbacks.
7. r[std-host.user-dir.macos] On `macos`, configuration appends `Library/Application Support` to HOME, and cache appends `Library/Caches`.
8. r[std-host.user-dir.unix-config] On other operating systems, configuration uses nonempty `XDG_CONFIG_HOME`, falling back to HOME with `.config` appended.
9. r[std-host.user-dir.unix-cache] On other operating systems, cache uses nonempty `XDG_CACHE_HOME`, falling back to HOME with `.cache` appended.
10. r[std-host.user-dir.unavailable] Missing or empty roots return `Ok(None)` when the corresponding fallback is also unavailable.
11. r[std-host.user-dir.env-contract] Ungranted environment reads retain the existing Env contract: they count as unavailable and preserve the host notice.
12. r[std-host.user-dir.relative] A selected nonempty root that is relative in its selected OS dialect returns `HostError.InvalidValue(variable, reason)`.
13. r[std-host.user-dir.no-fallback-invalid] An invalid selected root returns its error without trying another variable.
14. r[std-host.user-dir.text] A selected absolute root is preserved as text; appended fallback components use the selected dialect's lexical join.
15. r[std-host.user-dir.no-fs] These helpers neither create directories nor check existence, append application names, enumerate variables, or cache environment values globally.
16. r[std-host.user-dir.cost] Each helper reads only its needed variables and costs time linear in the selected text, doing no work when unused.

> **Why.** Directory policy composes ordinary Env and Sys providers, so deterministic tests can exercise every OS policy without inspecting the test machine.

## Temporary Directory

`temp_dir` returns where temporary files go, as Rust’s `std::env::temp_dir` does.

```hd complete
use std.host.{Env, temp_dir}
use std.path.Path

fn scratch_root() -> Path $ Env:
    temp_dir()
```

| Runtime dialect | Variables read, in order | When none is set and nonempty |
| --- | --- | --- |
| POSIX | `TMPDIR` | `/tmp` |
| Windows | `TMP`, `TEMP`, `USERPROFILE` | `C:\Windows` |

1. r[std-host.temp-dir.decl] `temp_dir() -> Path $ Env` returns the value of the first variable in the table for the runtime path dialect that is set and nonempty.
2. r[std-host.temp-dir.default] When no such variable is set and nonempty, `temp_dir` returns the table's fallback path.
3. r[std-host.temp-dir.text] The selected value is returned as written, neither checked nor made absolute; an ungranted variable counts as unset.
4. r[std-host.temp-dir.no-fs] `temp_dir` creates and checks nothing and needs no `Sys`, unlike `fs.temp_dir!`, which creates a new directory below its provider's temporary root.

> **Why.** Rust reads the same variables, and so do the hosts that root `fs.temp_dir!`.
> The runtime path dialect picks the variables, as for `split_paths`, so the helper needs only `Env`, and `ScriptedEnv` tests it.
> An empty `TMPDIR` falls back to `/tmp`, where Rust would return an empty path that no file operation accepts.

## PATH Strings

```hd complete
use std.host.split_paths
use std.path.Path

fn empty_entry() -> List[Path]:
    split_paths("").collect::[List[Path]]()  # One empty path
```

1. r[std-host.paths.split] `split_paths(text: string) -> SplitPaths` returns a lazy `Iterator[Path]`, using the runtime platform's PATH dialect without requiring `Env` or `Sys`.
2. r[std-host.paths.cursor] `SplitPaths` implements `Iterable[Path]` with `IntoIter = SplitPaths`, returning its remaining cursor by value.
3. r[std-host.paths.empty] Splitting retains leading, interior, and trailing empty entries; an empty string produces one empty path.
4. r[std-host.paths.posix] On POSIX, `:` separates entries and quotes have no special meaning.
5. r[std-host.paths.windows] On Windows, `;` separates entries outside double quotes; double quotes toggle quoting and are removed from returned entries.
6. r[std-host.paths.unmatched-quote] Windows splitting accepts an unmatched quote, treating the rest as quoted content.
7. r[std-host.paths.join] `join_paths[I < Iterable[Path]](paths: I) -> Result[string, HostError]` joins entries using the runtime platform's PATH dialect.
8. r[std-host.paths.join-posix] POSIX joining separates entries with `:` and rejects components containing `:` with `HostError.InvalidValue` naming `PATH`.
9. r[std-host.paths.join-windows] Windows joining separates entries with `;`, quotes entries containing `;`, and rejects double quotes with `HostError.InvalidValue` naming `PATH`.
10. r[std-host.paths.join-empty] Joining no entries returns an empty string.
11. r[std-host.paths.text-only] The operations preserve all other text, including NUL, without accessing the environment or filesystem.
12. r[std-host.paths.cost] Splitting scans each consumed input byte once and allocates only returned entries; joining takes linear time in total component bytes and entry count.

> **Why.** Rust's `std::env::split_paths` and `join_paths` use these lexical
> platform rules. An ordinary iterable cursor lets the two helpers compose
> without collecting an intermediate list.
