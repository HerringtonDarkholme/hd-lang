# The Standard Library, One Page Per Module

Each page is exactly what `hd doc std.MODULE` prints: every public item of
the module, with its signature and its whole documentation. Generated from
the std sources by `bash scripts/hd-tools.sh gen-std-api`; don't edit by
hand. Search them all for a name or a job word:

```sh
grep -n 'fn trim' reference/std/*.md
grep -il 'backoff' reference/std/*.md
```

A collection type's methods are on the page of the module that declares
it: `UniqList` is in [collections.uniq_list.md](collections.uniq_list.md).
For a body or an edge case, read the std source
([explore](../explore.md), step 5).

| Module | Summary |
| --- | --- |
| [`std.archive`](archive.md) | Archive formats: tar streams and zip archives. |
| [`std.archive.names`](archive.names.md) | The destination checks that `tar` and `zip` share when they unpack entries under a directory. |
| [`std.archive.tar`](archive.tar.md) | Tar streams, read and written in order. |
| [`std.archive.zip`](archive.zip.md) | Zip archives, read through their central directory and written entry by entry. |
| [`std.arena`](arena.md) | Arenas: values of any types that live and die together. |
| [`std.cli`](cli.md) | The command line: the host capability `Args`, a declaration builder, and parsed options. |
| [`std.cmp`](cmp.md) | Comparison: `PartialOrd`, `Ord` and `Ordering`, with `Eq` from `std.core`. |
| [`std.collections`](collections.md) | Collections: the `List` helpers, `UniqList`, `UniqMap`, `Set`, `Deque`, `Heap`, spans and views. |
| [`std.collections.deque`](collections.deque.md) | `Deque`, a double-ended queue in a ring buffer. |
| [`std.collections.heap`](collections.heap.md) | `Heap`, a binary max-heap, as Rust's `BinaryHeap`. |
| [`std.collections.list`](collections.list.md) | The `List` methods written in hd: sums, sorting, searching, grouping and `counts`. |
| [`std.collections.map`](collections.map.md) | The `Map` methods: `len`, `get` and `remove`, which are intrinsics, and those written in hd. |
| [`std.collections.set`](collections.set.md) | `Set`, a set of distinct elements in its map's deterministic order. |
| [`std.collections.sort`](collections.sort.md) | The stable sort behind `List.sort`: Rust's driftsort. |
| [`std.collections.span`](collections.span.md) | `Span` and `SpanMut`, live views of a list's elements. |
| [`std.collections.uniq_list`](collections.uniq_list.md) | `UniqList`, a uniquely owned growable list that may hold non-copyable elements. |
| [`std.collections.uniq_map`](collections.uniq_map.md) | `UniqMap`, a uniquely owned hash map whose values may be non-copyable. |
| [`std.collections.view`](collections.view.md) | `ListView`, a read-only window on a run of a list's elements. |
| [`std.compress`](compress.md) | DEFLATE data, raw or in its zlib or gzip container: whole buffers or streamed. |
| [`std.compress.deflate`](compress.deflate.md) | The DEFLATE encoder (RFC 1951) behind `std.compress`. |
| [`std.compress.huffman_internal`](compress.huffman_internal.md) | Code helpers that DEFLATE's encoder and decoder share. |
| [`std.compress.inflate`](compress.inflate.md) | The DEFLATE decoder (RFC 1951) behind `std.compress`. |
| [`std.console`](console.md) | The console: `println`, `eprintln`, standard input, and a recording provider for tests. |
| [`std.contract`](contract.md) | Contracts: `require`, `ensure` and their guards. |
| [`std.convert`](convert.md) | Conversion: the trait `From`, which postfix `?` uses, and `TryFrom`. |
| [`std.core`](core.md) | The core declarations that the primitives, `List`, `Map`, `Option` and `Result` name. |
| [`std.crypto`](crypto.md) | Cryptography: digests, AES, authenticated ciphers and secure random bytes. |
| [`std.crypto.aes`](crypto.aes.md) | The AES block cipher, in constant time. |
| [`std.crypto.block_internal`](crypto.block_internal.md) | The block-hash framing that `std.crypto`'s digests share. |
| [`std.crypto.cipher`](crypto.cipher.md) | Authenticated encryption over AES: AES-GCM. |
| [`std.crypto.md5`](crypto.md5.md) | The MD5 digest of bytes, per RFC 1321. |
| [`std.crypto.rand`](crypto.rand.md) | Secure random bytes from the host's `Random` provider. |
| [`std.crypto.sha1`](crypto.sha1.md) | The SHA-1 digest of bytes, per FIPS 180-4. |
| [`std.crypto.sha256`](crypto.sha256.md) | The SHA-256 hash of bytes, per FIPS 180-4. |
| [`std.crypto.sha512`](crypto.sha512.md) | The SHA-512 hash of bytes, per FIPS 180-4. |
| [`std.crypto.words_internal`](crypto.words_internal.md) | Word helpers that the hash functions share. |
| [`std.durable`](durable.md) | Durable steps. |
| [`std.encoding`](encoding.md) | Data formats: JSON, hex and base64, and the format-neutral serialization opt-in. |
| [`std.encoding.base64`](encoding.base64.md) | Bytes as base64 text, and back. |
| [`std.encoding.codec`](encoding.codec.md) | The parts the hex and base64 codecs share, such as `DecodeError`. |
| [`std.encoding.hex`](encoding.hex.md) | Bytes as hex text, and back. |
| [`std.encoding.inline_keys`](encoding.inline_keys.md) |  |
| [`std.encoding.json`](encoding.json.md) | JSON: the untyped `Json` value, its parser and writers, and typed `encode` and `decode`. |
| [`std.encoding.serde`](encoding.serde.md) | Format-neutral serialization: data kinds, field facts, and derive templates. |
| [`std.error`](error.md) | Errors: the trait `Error`, its source chain, `ErrorReport`, and `Result.context`. |
| [`std.float_text_internal`](float_text_internal.md) | Float text and float reading, private to std: `Display` for `f64` and `f32`, `to_fixed`, `to_precision`, and the rounding of `f64.parse`. |
| [`std.format`](format.md) | Formatting: `Display`, `Debug`, `debug`, `dbg` and `DebugWriter`. |
| [`std.fs`](fs.md) | Files: the host capabilities `FsRead` and `FsWrite`, `FsError`, `File`, and the test provider `MemoryFs`. |
| [`std.hash`](hash.md) | Hashing: `Hash`, `Hasher`, `DefaultHasher`, and checksums. |
| [`std.hash_crc32_internal`](hash_crc32_internal.md) | The slicing-by-8 tables of `std.hash.crc32`. |
| [`std.host`](host.md) | The host: the capabilities `Env`, `Sys` and `Signals`, their helpers, and test providers. |
| [`std.http`](http.md) | HTTP: the host capability `Http`, `get!`, `Request`, `Response`, and the test provider `ScriptedHttp`. |
| [`std.io`](io.md) | Byte streams: the traits `Read` and `Write`, `IoError`, `Cursor`, buffered readers and writers, and `copy!`. |
| [`std.iter`](iter.md) | Iterators: `Iterator`, user-defined cursors, and lazy, named adapters. |
| [`std.mem`](mem.md) | Moving values in and out of places: `replace`, `swap` and `take`. |
| [`std.meta`](meta.md) | What the compiler knows about code: domain markers, function facts, type identity and derivation. |
| [`std.net`](net.md) | Networking: the host capability `Net`, socket traits, and scripted test providers. |
| [`std.num`](num.md) | Numbers: the numeric traits, checked, wrapping and saturating arithmetic, and parse errors. |
| [`std.ops`](ops.md) | Operators: the operator and index traits, and the range types. |
| [`std.option`](option.md) | The methods of optional values, `T?`. |
| [`std.path`](path.md) | File system paths: `Path`, and the pure POSIX and Windows dialects. |
| [`std.path.posix`](path.posix.md) | Pure POSIX paths, whatever the host's dialect. |
| [`std.path.windows`](path.windows.md) | Pure Windows paths, whatever the host's dialect. |
| [`std.path_parts_internal`](path_parts_internal.md) | The component cursor that the path APIs share. |
| [`std.path_posix_internal`](path_posix_internal.md) | Pure POSIX path operations, independent of the host's path dialect. |
| [`std.path_windows_internal`](path_windows_internal.md) | The Windows path prefix and component parser behind `std.path`. |
| [`std.prelude`](prelude.md) | The prelude: the names every module has without a `use`. |
| [`std.prelude.testing`](prelude.testing.md) | The prelude names of test code, such as `it`, `assert` and `assert_equal`. |
| [`std.process`](process.md) | Processes: exit status, subprocesses through `Command`, and the test provider `ScriptedProcess`. |
| [`std.random`](random.md) | Random numbers: the host capability `Random` and its deterministic provider. |
| [`std.regex`](regex.md) | Regular expressions in the RE2 subset. |
| [`std.regex.unicode`](regex.unicode.md) | The Unicode property and case-folding tables of regex classes. |
| [`std.remote`](remote.md) | Execution boundaries: homes, served functions, workers, and the HTTP adapters. |
| [`std.result`](result.md) | The methods of `Result[T, E]`. |
| [`std.simd`](simd.md) | SIMD: `Simd[T, N]` and `Mask[T, N]`, `N` lanes of `T` operated on together. |
| [`std.sync`](sync.md) | Shared ownership and shared state across threads. |
| [`std.task`](task.md) | Tasks: suspension, `join!`, `race!`, timeouts, retries, and channels. |
| [`std.testing`](testing.md) | Testing: `it`, `it_each`, `it_prop`, assertions, snapshots, and the runner capabilities. |
| [`std.testing.arbitrary`](testing.arbitrary.md) | The fact that a derived `Arbitrary` reads. |
| [`std.testing.engine`](testing.engine.md) | The property-test engine that `hd test` runs beside the test module. |
| [`std.text`](text.md) | Text: the `string` methods, `join`, and `StringBuilder`. |
| [`std.thread`](thread.md) | Scoped threads on one heap. |
| [`std.time`](time.md) | Time: `Duration` and its suffixes, the capability `Clock`, `Timestamp`, `Instant`, and `Date`. |
| [`std.url`](url.md) | URI references (RFC 3986): parsing, components, and percent-encoding. |
| [`std.url_internal`](url_internal.md) | The URI and form implementation that `std.url` and `std.http` share. |
| [`std.validate`](validate.md) | Validation of values after decoding or construction. |
