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
it: `Deque` is in [collections.deque.md](collections.deque.md).
For a body or an edge case, read the std source
([explore](../explore.md), step 5).

| Module | Summary |
| --- | --- |
| [`std.archive`](archive.md) | Archive formats: tar streams and zip files. |
| [`std.archive.names`](archive.names.md) | The destination checks that `tar` and `zip` share when they unpack entries under a directory. |
| [`std.archive.tar`](archive.tar.md) | Tar streams, read and written in order. |
| [`std.archive.zip`](archive.zip.md) | Zip archives, read through their central directory and written one entry at a time. |
| [`std.arena`](arena.md) | Arenas: values of any type that live and die together. |
| [`std.cli`](cli.md) | Parse command-line options, flags and positional arguments and show usage. |
| [`std.cmp`](cmp.md) | Comparing and ordering values: `std.cmp.Eq`, `std.cmp.PartialOrd`, `std.cmp.Ord` and `std.cmp.Ordering`. |
| [`std.collections`](collections.md) | The collection types: `std.collections.List`, `std.collections.Map`, `std.collections.Set`, `std.collections.Deque`, `std.collections.Heap`, and the views `std.collections.Span` and `std.collections.SpanMut`. |
| [`std.collections.deque`](collections.deque.md) | A queue with fast access to both ends. |
| [`std.collections.heap`](collections.heap.md) | A priority queue that gives the largest item first. |
| [`std.collections.list`](collections.list.md) | A growable list of values, in order. |
| [`std.collections.map`](collections.map.md) | Look up values by key, count occurrences and group items. |
| [`std.collections.set`](collections.set.md) | A set of distinct values. |
| [`std.collections.sort`](collections.sort.md) | The stable sort that `List.sort`, `sort_by` and `sort_by_key` use. |
| [`std.collections.span`](collections.span.md) | Views of a list's elements that copy nothing. |
| [`std.compress`](compress.md) | Compression and decompression of DEFLATE data, as raw DEFLATE, zlib or gzip. |
| [`std.compress.deflate`](compress.deflate.md) | The DEFLATE encoder (RFC 1951) behind `std.compress`. |
| [`std.compress.huffman_internal`](compress.huffman_internal.md) | Code helpers that DEFLATE's encoder and decoder share. |
| [`std.compress.inflate`](compress.inflate.md) | The DEFLATE decoder (RFC 1951) behind `std.compress`. |
| [`std.console`](console.md) | Print text, read from standard input, and test programs that do both. |
| [`std.contract`](contract.md) | State what a function needs and what it promises with runtime checks. |
| [`std.convert`](convert.md) | Converting one type to another: `std.convert.From` for conversions that always work, `std.convert.TryFrom` for those that can fail. |
| [`std.core`](core.md) | The core declarations that the primitives, `List`, `Map`, `Option` and `Result` name. |
| [`std.crypto`](crypto.md) | Cryptography: hashes, HMAC, AES, authenticated encryption and secure random bytes. |
| [`std.crypto.aes`](crypto.aes.md) | The AES block cipher: encrypts and decrypts one 16-byte block, in constant time. |
| [`std.crypto.block_internal`](crypto.block_internal.md) | The block-hash framing that `std.crypto`'s digests share. |
| [`std.crypto.cipher`](crypto.cipher.md) | Authenticated encryption with AES-GCM, and AES counter mode. |
| [`std.crypto.md5`](crypto.md5.md) | The MD5 hash, 16 bytes. |
| [`std.crypto.rand`](crypto.rand.md) | Secure random bytes for keys, nonces and salts. |
| [`std.crypto.sha1`](crypto.sha1.md) | The SHA-1 hash, 20 bytes. |
| [`std.crypto.sha256`](crypto.sha256.md) | The SHA-256 hash, 32 bytes, from FIPS 180-4. |
| [`std.crypto.sha512`](crypto.sha512.md) | The SHA-512 hash, 64 bytes, from FIPS 180-4. |
| [`std.crypto.words_internal`](crypto.words_internal.md) | Word helpers that the hash functions share. |
| [`std.durable`](durable.md) | Durable steps: functions whose results a run keeps, so a resumed run does not repeat them. |
| [`std.encoding`](encoding.md) | Data formats: JSON, hex, base64, and the serialization traits they build on. |
| [`std.encoding.base64`](encoding.base64.md) | Bytes as base64 text, and back. |
| [`std.encoding.codec`](encoding.codec.md) | The parts that the hex and base64 decoders share. |
| [`std.encoding.hex`](encoding.hex.md) | Bytes as hexadecimal text, and back. |
| [`std.encoding.inline_keys`](encoding.inline_keys.md) | std.encoding.inline_keys.InlineFactory  pub type InlineFactory = fn(usize?) -> (InlineShape?)  Makes the key description of a type, or of one of its variants, for a format that checks flattened keys; for format authors. std.encoding.inline_keys.InlineFields  pub struct InlineFields  The key names a flattened type contributes to its parent object, and the descriptions of its own flattened parts; for format authors. std.encoding.inline_keys.InlineShape  pub struct InlineShape  A static description of the keys a derived type can write, used by formats to catch duplicate keys; for format authors. std.encoding.inline_keys.InlineCache  pub struct InlineCache |
| [`std.encoding.json`](encoding.json.md) | Read and write JSON text. |
| [`std.encoding.serde`](encoding.serde.md) | Serialization that does not depend on a format: the traits, the field attributes and the enum styles. |
| [`std.error`](error.md) | Define errors, inspect their causes and prepare a report to print. |
| [`std.float_text_internal`](float_text_internal.md) | Float text and float reading, private to std: `Display` for `f64` and `f32`, `to_fixed`, `to_precision`, and the rounding of `f64.parse`. |
| [`std.format`](format.md) | Turning values into text: `std.format.Display` for people, `std.format.Debug` for programmers. |
| [`std.fs`](fs.md) | Read and write files and directories. |
| [`std.hash`](hash.md) | Hash map keys and compute CRC-32 and Adler-32 checksums. |
| [`std.hash_crc32_internal`](hash_crc32_internal.md) | The slicing-by-8 tables of `std.hash.crc32`. |
| [`std.host`](host.md) | The host around the program: environment variables, system facts, directories and signals. |
| [`std.http`](http.md) | Send HTTP requests, handle HTTP requests, and test both without a network. |
| [`std.io`](io.md) | Read and write bytes: the traits every stream shares, and tools to buffer and copy them. |
| [`std.iter`](iter.md) | Transform lazy sequences with iterators. |
| [`std.mem`](mem.md) | Moving values in and out of places: `std.mem.replace`, `std.mem.swap` and `std.mem.take`. |
| [`std.meta`](meta.md) | Inspect runtime types, locate callers and work with compiler metadata. |
| [`std.net`](net.md) | Open TCP and UDP sockets and look up host names. |
| [`std.num`](num.md) | Work with integer overflow, bit operations and floating-point math. |
| [`std.ops`](ops.md) | Operators, indexing, ranges, defaults and cleanup guards: the traits behind the language's syntax. |
| [`std.option`](option.md) | Methods for optional values: a `T?` that holds `.Some(value)` or `.None`. |
| [`std.path`](path.md) | Join, split, compare and tidy file system paths without touching the disk. |
| [`std.path.posix`](path.posix.md) | Paths written in the POSIX style, on any machine. |
| [`std.path.windows`](path.windows.md) | Paths written in the Windows style, on any machine. |
| [`std.path_parts_internal`](path_parts_internal.md) | The component cursor that the path APIs share. |
| [`std.path_posix_internal`](path_posix_internal.md) | Pure POSIX path operations, independent of the host's path dialect. |
| [`std.path_windows_internal`](path_windows_internal.md) | The Windows path prefix and component parser behind `std.path`. |
| [`std.prelude`](prelude.md) | The prelude: the names every module has without a `use`. |
| [`std.prelude.testing`](prelude.testing.md) | The prelude names of test code, such as `it`, `assert` and `assert_equal`. |
| [`std.random`](random.md) | Generate repeatable random numbers for simulations and tests or draw random bytes from the system. |
| [`std.regex`](regex.md) | Search, capture, replace and split text with regular expressions. |
| [`std.regex.unicode`](regex.unicode.md) | The Unicode property and case-folding tables behind `\p{...}` classes and `(?i)` matching in `std.regex`. |
| [`std.remote`](remote.md) | Call remote objects over a transport or run work in another program instance. |
| [`std.result`](result.md) | Handle a success value or an error with `Result[T, E]`. |
| [`std.simd`](simd.md) | SIMD: `Simd[T, N]` and `Mask[T, N]`, `N` lanes of `T` operated on together. |
| [`std.sync`](sync.md) | Share data between threads with `std.sync.Arc`, atomics, locks, condition variables and one-time cells. |
| [`std.task`](task.md) | Run waits together, with deadlines, retries and channels. |
| [`std.testing`](testing.md) | Write assertions, table tests, property tests and snapshots. |
| [`std.testing.arbitrary`](testing.arbitrary.md) | The fact that a derived `Arbitrary` reads. |
| [`std.testing.engine`](testing.engine.md) | The property-test engine that `hd test` runs beside the test module. |
| [`std.text`](text.md) | Work with text: search, split, trim, convert and build `string` values. |
| [`std.thread`](thread.md) | Threads that share one heap: `std.thread.scope` for parallel work that borrows, `background!` for work off the main thread. |
| [`std.time`](time.md) | Measure elapsed time, read the clock and work with calendar dates. |
| [`std.url`](url.md) | Parse, build and compare URLs, and percent-encode text for them. |
| [`std.url_internal`](url_internal.md) | The URI and form implementation that `std.url` and `std.http` share. |
| [`std.validate`](validate.md) | Check ranges, lengths, formats and custom rules after building or decoding a value. |
