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
| [`std.cli`](cli.md) | Read the command line: declare the options and flags, parse the arguments, and show usage. |
| [`std.cmp`](cmp.md) | Comparing and ordering values: [`Eq`], [`PartialOrd`], [`Ord`] and [`Ordering`]. |
| [`std.collections`](collections.md) | The collection types: [`List`], [`Map`], [`Set`], [`Deque`], [`Heap`], and the views [`Span`] and [`SpanMut`]. |
| [`std.collections.deque`](collections.deque.md) | A queue with fast access to both ends. |
| [`std.collections.heap`](collections.heap.md) | A priority queue that gives the largest item first. |
| [`std.collections.list`](collections.list.md) | A growable list of values, in order. |
| [`std.collections.map`](collections.map.md) | A table that finds a value by its key. |
| [`std.collections.set`](collections.set.md) | A set of distinct values. |
| [`std.collections.sort`](collections.sort.md) | The stable sort that `List.sort`, `sort_by` and `sort_by_key` use. |
| [`std.collections.span`](collections.span.md) | Views of a list's elements that copy nothing. |
| [`std.compress`](compress.md) | Compression and decompression of DEFLATE data, as raw DEFLATE, zlib or gzip. |
| [`std.compress.deflate`](compress.deflate.md) | The DEFLATE encoder (RFC 1951) behind `std.compress`. |
| [`std.compress.huffman_internal`](compress.huffman_internal.md) | Code helpers that DEFLATE's encoder and decoder share. |
| [`std.compress.inflate`](compress.inflate.md) | The DEFLATE decoder (RFC 1951) behind `std.compress`. |
| [`std.console`](console.md) | Print text, read from standard input, and test programs that do both. |
| [`std.contract`](contract.md) | Contracts: state what a function needs and what it promises, checked while it runs. |
| [`std.convert`](convert.md) | Converting one type to another: [`From`] for conversions that always work, [`TryFrom`] for those that can fail. |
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
| [`std.encoding.inline_keys`](encoding.inline_keys.md) |  |
| [`std.encoding.json`](encoding.json.md) | Read and write JSON text. |
| [`std.encoding.serde`](encoding.serde.md) | Serialization that does not depend on a format: the traits, the field attributes and the enum styles. |
| [`std.error`](error.md) | The error trait, the chain of causes behind an error, and a report to print. |
| [`std.float_text_internal`](float_text_internal.md) | Float text and float reading, private to std: `Display` for `f64` and `f32`, `to_fixed`, `to_precision`, and the rounding of `f64.parse`. |
| [`std.format`](format.md) | Turning values into text: [`Display`] for people, [`Debug`] for programmers. |
| [`std.fs`](fs.md) | Read and write files and directories. |
| [`std.hash`](hash.md) | Hashing and checksums: [`Hash`] for map keys, hashers, and CRC-32 and Adler-32. |
| [`std.hash_crc32_internal`](hash_crc32_internal.md) | The slicing-by-8 tables of `std.hash.crc32`. |
| [`std.host`](host.md) | The host around the program: environment variables, system facts, directories and signals. |
| [`std.http`](http.md) | Send HTTP requests, handle HTTP requests, and test both without a network. |
| [`std.io`](io.md) | Read and write bytes: the traits every stream shares, and tools to buffer and copy them. |
| [`std.iter`](iter.md) | Iterators: lazy sequences you transform with `map`, `filter` and friends. |
| [`std.mem`](mem.md) | Moving values in and out of places: [`replace`], [`swap`] and [`take`]. |
| [`std.meta`](meta.md) | What the compiler knows about code: markers, runtime type identity, call sites and annotation machinery. |
| [`std.net`](net.md) | Open TCP and UDP sockets and look up host names. |
| [`std.num`](num.md) | Numbers: arithmetic that states what happens on overflow, bit operations, and floating-point math. |
| [`std.num.complex`](num.complex.md) | Complex numbers with `f32` or `f64` components. |
| [`std.ops`](ops.md) | Operators, indexing, ranges, defaults and cleanup guards: the traits behind the language's syntax. |
| [`std.option`](option.md) | Methods for optional values: a `T?` that holds `.Some(value)` or `.None`. |
| [`std.path`](path.md) | Work with file system paths as values: join, split, compare and tidy them without touching the disk. |
| [`std.path.posix`](path.posix.md) | Paths written in the POSIX style, on any machine. |
| [`std.path.windows`](path.windows.md) | Paths written in the Windows style, on any machine. |
| [`std.path_parts_internal`](path_parts_internal.md) | The component cursor that the path APIs share. |
| [`std.path_posix_internal`](path_posix_internal.md) | Pure POSIX path operations, independent of the host's path dialect. |
| [`std.path_windows_internal`](path_windows_internal.md) | The Windows path prefix and component parser behind `std.path`. |
| [`std.prelude`](prelude.md) | The prelude: the names every module has without a `use`. |
| [`std.prelude.testing`](prelude.testing.md) | The prelude names of test code, such as `it`, `assert` and `assert_equal`. |
| [`std.process`](process.md) | Start other programs and wait for them, and the exit status a program returns. |
| [`std.random`](random.md) | Random numbers: a seeded generator for simulations and tests, and random bytes from the system. |
| [`std.regex`](regex.md) | Regular expressions that match in linear time. |
| [`std.regex.unicode`](regex.unicode.md) | The Unicode property and case-folding tables behind `\p{...}` classes and `(?i)` matching in `std.regex`. |
| [`std.remote`](remote.md) | Calls across a boundary: remote objects served by a home, workers, and the HTTP adapters that carry them. |
| [`std.result`](result.md) | Methods for `Result[T, E]`: a success value, or an error. |
| [`std.simd`](simd.md) | SIMD: `Simd[T, N]` and `Mask[T, N]`, `N` lanes of `T` operated on together. |
| [`std.sync`](sync.md) | Sharing data between threads: [`Arc`], atomics, locks, condition variables and one-time cells. |
| [`std.task`](task.md) | Run waits together, with deadlines, retries and channels. |
| [`std.testing`](testing.md) | Testing: assertions, table tests, property tests, snapshots and test helpers. |
| [`std.testing.arbitrary`](testing.arbitrary.md) | The fact that a derived `Arbitrary` reads. |
| [`std.testing.engine`](testing.engine.md) | The property-test engine that `hd test` runs beside the test module. |
| [`std.text`](text.md) | Work with text: search, split, trim, convert and build `string` values. |
| [`std.thread`](thread.md) | Threads that share one heap: [`scope`] for parallel work that borrows, [`background!`] for work off the main thread. |
| [`std.time`](time.md) | Lengths of time, points in time, the clock that reads them, and calendar dates. |
| [`std.url`](url.md) | Parse, build and compare URLs, and percent-encode text for them. |
| [`std.url_internal`](url_internal.md) | The URI and form implementation that `std.url` and `std.http` share. |
| [`std.validate`](validate.md) | Validation of a value after it is decoded or built: ranges, lengths, formats and your own checks. |
