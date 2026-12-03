# The Standard Library, One File Per Module

Each file lists one module's public items, one per line: full name,
signature, and a one-line summary. Generated from the current-main SDK's
`hd doc` output; don't edit by hand.

Regenerate every module reference and this index from the repository root:

```sh
bash scripts/hd-tools.sh gen-std-api
bash scripts/hd-tools.sh gen-std-api --check
```

The task runs on released stage0, but reads documentation with an existing
current-main SDK: `target/tools/hd`, `target/release/hd`, or `target/debug/hd`.
Use `--hd PATH` or `HD_DOC` to select another binary, and `HD_DOC_STD` to
select its std tree. Relative overrides are based at the repository root.
Its std sources must match `lib/std`; it never builds a compiler. The strict
`gen-std-api --check` runs in Test / Build after the main SDK is packaged.
Local `check-spec` skips this check with a notice if no matching SDK exists.
The dependent Test / Checks job uses `check-spec --skip-std-api` to avoid
repeating the strict check. Package a local native build with the existing `std-assets native BUILD_JSON DESTINATION`
task when its adjacent `lib/std` tree is missing.

Open the one module you need, or search them all:

```sh
rg 'split' .agents/skills/hd-lang/reference/std/
rg 'pub fn' .agents/skills/hd-lang/reference/std/time.txt
```

For what to use for a job, read [std.md](../../std.md) first. For one
item's full text and examples, run `hd doc std.time.sleep` inside any package.
The module set is the directory's `*.txt` references; add a module file to
include another module in subsequent regenerations.

| Module | File | Items | First names |
| --- | --- | ---: | --- |
| `std.arena` | [arena.txt](arena.txt) | 4 | `Arena` |
| `std.cli` | [cli.txt](cli.txt) | 28 | `ArgKind`, `Arg`, `ArgParser`, `Parsed`, `CliError`, `Cli`, `Short`, `short`, ... |
| `std.cmp` | [cmp.txt](cmp.txt) | 15 | `Ordering`, `PartialOrd`, `Ord`, `min`, `max`, `clamp`, `Reverse`, `Id`, ... |
| `std.collections.deque` | [collections.deque.txt](collections.deque.txt) | 13 | `Deque`, `DequeIter` |
| `std.collections.heap` | [collections.heap.txt](collections.heap.txt) | 8 | `Heap` |
| `std.collections.list` | [collections.list.txt](collections.list.txt) | 61 | `before`, `counts`, `ListDrain`, `list_reserve`, `List` |
| `std.collections.map` | [collections.map.txt](collections.map.txt) | 16 | `MapKeys`, `MapValues`, `MapDrain`, `Map` |
| `std.collections.set` | [collections.set.txt](collections.set.txt) | 12 | `Set`, `SetIter`, `Union`, `Intersection` |
| `std.console` | [console.txt](console.txt) | 28 | `Console`, `ConsoleInput`, `read_line`, `read_all`, `MemoryConsole`, `println`, `print`, `eprintln`, ... |
| `std.contract` | [contract.txt](contract.txt) | 4 | `EnsureGuard`, `ensure`, `require` |
| `std.convert` | [convert.txt](convert.txt) | 3 | `From`, `TryFrom`, `CharTryFromError` |
| `std.crypto` | [crypto.txt](crypto.txt) | 2 | `Digest` |
| `std.crypto.aes` | [crypto.aes.txt](crypto.aes.txt) | 7 | `AesError`, `Aes` |
| `std.crypto.cipher` | [crypto.cipher.txt](crypto.cipher.txt) | 13 | `Block`, `CipherError`, `Gcm`, `Ctr` |
| `std.crypto.sha256` | [crypto.sha256.txt](crypto.sha256.txt) | 6 | `sha256`, `Sha256` |
| `std.crypto.sha512` | [crypto.sha512.txt](crypto.sha512.txt) | 6 | `sha512`, `Sha512` |
| `std.encoding.base64` | [encoding.base64.txt](encoding.base64.txt) | 3 | `Base64` |
| `std.encoding.hex` | [encoding.hex.txt](encoding.hex.txt) | 2 | `hex_encode`, `hex_decode` |
| `std.encoding.json` | [encoding.json.txt](encoding.json.txt) | 39 | `Json`, `JsonObject`, `JsonObjectIter`, `Number`, `JsonError`, `parse`, `to_json`, `from_json`, ... |
| `std.error` | [error.txt](error.txt) | 6 | `Error`, `ErrorReport`, `report_of`, `message` |
| `std.format` | [format.txt](format.txt) | 24 | `Display`, `Debug`, `DebugWriter`, `DebugStruct`, `DebugTuple`, `DebugList`, `DebugMap`, `debug`, ... |
| `std.fs` | [fs.txt](fs.txt) | 63 | `FsError`, `EntryKind`, `FileId`, `Entry`, `FsRead`, `File`, `open`, `OpenOptions`, ... |
| `std.hash` | [hash.txt](hash.txt) | 11 | `Fnv1a`, `hash_of`, `DefaultHasher`, `crc32`, `adler32`, `Hash`, `Hasher` |
| `std.host` | [host.txt](host.txt) | 24 | `Signal`, `Signals`, `ScriptedSignals`, `Env`, `env`, `vars`, `env_as`, `env_decode`, ... |
| `std.http` | [http.txt](http.txt) | 109 | `HttpStatus`, `HeaderName`, `HeaderError`, `Body`, `BodyError`, `Headers`, `MultipartPart`, `Multipart`, ... |
| `std.io` | [io.txt](io.txt) | 44 | `IoError`, `Read`, `ByRef`, `DynRead`, `Write`, `ReadAt`, `read_to_end`, `read_exact`, ... |
| `std.iter` | [iter.txt](iter.txt) | 57 | `Iterator`, `ByRef`, `Peekable`, `Sum`, `Product`, `DynIterator`, `FromFn`, `from_fn`, ... |
| `std.meta` | [meta.txt](meta.txt) | 72 | `Marker`, `Send`, `Sync`, `Wire`, `facts_of`, `Target`, `Annotate`, `annotate`, ... |
| `std.net` | [net.txt](net.txt) | 39 | `NetError`, `Net`, `lookup`, `connect`, `listen`, `bind_udp`, `TcpStream`, `TcpListener`, ... |
| `std.num` | [num.txt](num.txt) | 138 | `Num`, `Integer`, `Float`, `ParseNumberError`, `TryFromIntError`, `N`, `i8`, `i16`, ... |
| `std.ops` | [ops.txt](ops.txt) | 59 | `NumSuffix`, `num_suffix`, `StrPrefix`, `str_prefix`, `Template`, `Add`, `Sub`, `Mul`, ... |
| `std.path` | [path.txt](path.txt) | 25 | `Dialect`, `Path`, `absolute`, `main_separator`, `is_separator`, `Component`, `Components`, `Ancestors` |
| `std.path.posix` | [path.posix.txt](path.posix.txt) | 19 | `MAIN_SEPARATOR`, `is_separator`, `components`, `ancestors`, `starts_with`, `ends_with`, `file_prefix`, `with_file_name`, ... |
| `std.path.windows` | [path.windows.txt](path.windows.txt) | 19 | `MAIN_SEPARATOR`, `is_separator`, `components`, `ancestors`, `starts_with`, `ends_with`, `file_prefix`, `with_file_name`, ... |
| `std.process` | [process.txt](process.txt) | 77 | `ExitCode`, `Termination`, `ProcessOutput`, `ProcessOutputBytes`, `ProcessError`, `Stdio`, `Command`, `Process`, ... |
| `std.random` | [random.txt](random.txt) | 14 | `Random`, `fill`, `SeededRandom`, `Rng`, `rng` |
| `std.regex` | [regex.txt](regex.txt) | 32 | `escape`, `Regex`, `Match`, `Captures`, `RegexError`, `Replacer`, `Matches`, `CaptureMatches`, ... |
| `std.result` | [result.txt](result.txt) | 16 | `Result` |
| `std.sync` | [sync.txt](sync.txt) | 61 | `Arc`, `Weak`, `LoadOrdering`, `StoreOrdering`, `UpdateOrdering`, `AtomicValue`, `AtomicInt`, `Atomic`, ... |
| `std.task` | [task.txt](task.txt) | 33 | `Layer`, `apply`, `race`, `BlockOn`, `block_on`, `CleanupEnd`, `Backoff`, `TimedOut`, ... |
| `std.testing` | [testing.txt](testing.txt) | 32 | `TestRunner`, `CaseRequest`, `TestExecution`, `Choices`, `Arbitrary`, `it_each`, `it_prop`, `it_prop_with`, ... |
| `std.text` | [text.txt](text.txt) | 74 | `r`, `interpolate`, `EscapeError`, `process_escapes`, `Utf8Error`, `Parse`, `ParseBoolError`, `ParseCharError`, ... |
| `std.thread` | [thread.txt](thread.txt) | 6 | `Scope`, `Handle`, `scope`, `background` |
| `std.time` | [time.txt](time.txt) | 58 | `Duration`, `ms`, `s`, `minutes`, `h`, `Clock`, `now`, `monotonic`, ... |
| `std.url` | [url.txt](url.txt) | 13 | `UrlError`, `encode_component`, `decode_component`, `Url`, `UrlComponent` |
| `std.validate` | [validate.txt](validate.txt) | 41 | `PathStep`, `Problem`, `Violation`, `ValidationError`, `ValidationContext`, `Validate`, `Rule`, `HasLength`, ... |
