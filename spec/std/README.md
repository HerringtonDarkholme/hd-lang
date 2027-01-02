# Standard Library Specification

This directory holds the stdlib tier of the specification. The numbered
chapters in [`lang/`](../README.md#contents) are the language tier.
Both tiers are one specification, written to one
[Specification Style](../STYLE.md), with one conformance suite.

## Tiers

| Tier | Holds | Where |
| --- | --- | --- |
| language | syntax, static and dynamic semantics, intrinsics, and every std item the compiler must know by name | the [numbered chapters](../README.md#contents) |
| stdlib | std APIs that `lib/std` writes in ordinary hd over the language tier | this directory |
| CLI | how the `hd` command finds and runs a package or a single file | [Command Line](../cli/command-line.md) |

The language tier names a std item only when the compiler must know it:

- a lang item, such as `Iterable` for `for`, `std.process.Termination`, or
  a `std.ops` operator trait;
- an intrinsic, such as `List.push`, `string.len`, or `facts_of(f)`;
- a prelude name and its signature;
- the functions of the test registration calls `it`, `it_each`, `it_prop`,
  and `it_prop_with`, with their position rules and diagnostics;
- the conformance harness: `it`, `assert`, `assert_equal`, and `println`.

This tier keeps what those registration functions do when a test runs:
table rows, property generation and shrinking, the runner capabilities,
reporting, and snapshots ([Testing](testing.md)).

Every other decided std API belongs in this directory.

### The Tier Test

> Could `lib/std` implement the item in ordinary hd, over language-tier
> items only, with no compiler knowledge of its name, and keep the same
> observable behavior?

Yes puts the item in the stdlib tier. A diagnostic code about the item, a
language rule that names it, or a position rule that lists it each mean
no.

Only `std` may add inherent methods to built-in types
([`trait.own.inherent.std`](../lang/09-traits.md#r-trait.own.inherent.std)).
That alone does not make a method language-tier.

## Standard Library Primitives

`lib/std` is ordinary hd over the language tier, plus the primitives
below. A primitive is a function or a method whose body the
implementation supplies. A primitive function is declared once: in the
std-only runtime module `std.rt.bytes` when several std modules call it
([`module.rt.bytes`](../lang/10-modules.md#r-module.rt.bytes)), else
privately in the one module that calls it. So no program calls it. The specification has no
syntax for declaring one; the reference implementation writes
`@intrinsic("name")` before it. A primitive operation is an
[intrinsic method](../lang/09-traits.md#intrinsic-methods), which any
program may call.

Any primitive not in these tables needs the owner's approval.

**Representation.** These read or build the run-time layout of a string,
a `char`, a list or a map, or are one machine operation on a number.

| Primitive | Signature | Why it is a primitive |
| --- | --- | --- |
| `bytes_len` | `(s: string) -> usize` | reads the byte length of a string's representation |
| `bytes_at` | `(s: string, i: usize) -> u8` | reads one byte of a string's representation |
| `bytes_slice` | `(s: string, start: usize, end: usize) -> string` | shares the bytes in constant time, as [`module.string.slice.shared`](../lang/10-modules.md#r-module.string.slice.shared) requires |
| `string_from_bytes` | `(bytes: List[u8]) -> string`; owned raw form `(bytes: Buffer[u8], len: usize) -> string`; initialized string-room form `(room: string, start: usize, len: usize) -> string` | builds text from initialized UTF-8 bytes; an unshared list or owned raw room transfers to the string without a release-build copy |
| `string_to_bytes` | `string.to_utf8(self) -> List[u8]`, an intrinsic method of `std.core` | builds a list of exactly a string's bytes in one sized allocation and one copy, which an hd loop over `bytes_at` and `push` cannot do; `std.core` declares it, since `Hasher.write_str` writes a string's bytes |
| `format_int` | `[N < Integer](value: N, destination: Ptr[u8]) -> (usize, usize)` | initializes twenty bytes of caller-owned room and writes decimal digits, including a negative sign, into its tail; returns the digit offset and length, allocates nothing, and has an ordinary-hd string-returning wrapper |
| `char_scalar`, `char_from_scalar` | `(c: char) -> u32`, `(point: u32) -> char?` | a `char` is its scalar value at run time; `char_from_scalar` gives `.None` for a value that is not a Unicode scalar value, a surrogate or one above `0x10FFFF` |
| `f64_to_bits`, `f64_from_bits` | `(value: f64) -> u64`, `(bits: u64) -> f64` | the bit cast between an `f64` and its IEEE 754 pattern, one reinterpret instruction; hd has no other way to read a NaN's sign, which [`std-num.float-bits.to`](num.md#r-std-num.float-bits.to) and `total_cmp` need |
| `f32_to_bits`, `f32_from_bits` | `(value: f32) -> u32`, `(bits: u32) -> f32` | the same bit cast for `f32` |
| `int_min`, `int_max` | `[N < Integer]() -> N` | private implementation hooks for `Integer::min_value()` and `Integer::max_value()` |
| `int_wrapping_add`, `int_wrapping_sub`, `int_wrapping_mul` | the methods `wrapping_add`, `wrapping_sub`, `wrapping_mul` of `impl[N < Integer] N`: `(self, other: N) -> N` | one machine instruction that wraps in every profile, where `+`, `-` and `*` panic on overflow in a debug or test build |
| `int_count_ones`, `int_leading_zeros`, `int_trailing_zeros` | the methods `count_ones`, `leading_zeros`, `trailing_zeros` of `impl[N < Integer] N`: `(self) -> u32` | one machine instruction (`popcnt`, `clz`, `ctz`) at the type's width |
| `int_rotate_left`, `int_rotate_right` | the methods `rotate_left`, `rotate_right` of `impl[N < Integer] N`: `(self, count: u32) -> N` | a native rotate at 32 or 64 bits, or masked logical shifts below 32 bits; the count is always modulo the declared width |
| `list_truncate` | `[T](items: &mut List[T], len: usize) -> void` | shortens the list `items` refers to, to its first `len` elements, the one hook under `List.pop`, `insert`, `remove` and `clear`; panics when `len` is greater than the size. Panic: `index-out-of-bounds` |
| `list_extend` | `[T](items: &mut List[T], other: List[T]) -> void` | appends `other`'s elements to the list `items` refers to with one capacity check and one copy of all of them, where `push` in a loop checks and may grow once per element; `List.extend` is this call. `other` may be the list itself |
| `list_room` | `[T](items: &mut List[T], extra: usize, most: usize) -> void` | moves the buffer of the list `items` refers to, with at most one new buffer, to a capacity of at least `len + extra` and at most `most` unless the elements need more: when it has no room it grows to the larger of the need and twice the length plus 4, where pushing elements would grow it once per doubling; when it holds more than `most` it moves to `max(most, len)`. A shared buffer moves only when `extra` is more than 0, so the room is the list's own. `List.reserve` (`most` the largest `usize`), `List.shrink_to_fit` (`extra` 0, `most` the length) and `list_extend` use it |
| `map_probe` | the body of `Map.get_or_insert(&mut self, key: K, default: V) -> &mut V` | finds or inserts a key's entry in one probe of the map's table and returns a reference into it ([`module.map.probe.get-or-insert.decl`](../lang/10-modules.md#r-module.map.probe.get-or-insert.decl)) |
| `map_steps` | `[K < Eq & Hash, V](entries: Map[K, V]) -> fn(usize) -> (usize, (K, V))?` | the step function of a map cursor: from entry number `at` on, the first live entry and its number, or `.None` past the last; it reads the table's entry order, which only the compiler lays out |

**Scans.** These search the bytes of a string. Each has an hd reference body
that defines its result, and an implementation may supply a faster body
that gives the same result.

| Primitive | Signature | Why it is a primitive |
| --- | --- | --- |
| `bytes_index_set` | `(s: string, from: usize, w0: u64, w1: u64, w2: u64, w3: u64) -> usize` | the offset of the first byte at or after `from` in the 256-bit set `w0`..`w3` (byte `b` is bit `b % 64` of word `b / 64`), or `bytes_len(s)` when there is none; SIMD tests 16 bytes per step where an hd loop tests one, and JSON encoding and parsing scan every string byte for their escape set |
| `bytes_index` | `(s: string, from: usize, byte: u8) -> usize` | the offset of the first byte at or after `from` equal to `byte`, or `bytes_len(s)` when there is none; SIMD compares 16 bytes per step where an hd loop compares one, and one-byte `find`, `split`, `count`, `replace` and `lines`, the regex literal prefilter and the JSON pointer scan are all this search |
| `bytes_mismatch` | `(left: string, right: string) -> usize` | the offset of the first position where `left` and `right` differ; when one is a prefix of the other, the shorter length, and when they are equal, their common length; SIMD compares 16 bytes of each per step where an hd loop compares one, and string `==` and ordering, `starts_with` and `ends_with` are all this comparison |
| `bytes_index_pair` | `(s: string, from: usize, first: u8, last: u8, gap: usize) -> usize` | the offset of the first `i >= from` with `i + gap < bytes_len(s)`, byte `i` equal to `first` and byte `i + gap` equal to `last`, or `bytes_len(s)` when there is none; SIMD tests 16 offsets per step where an hd loop tests one, and `find`, `split` and the other multi-byte substring searches use it to skip to a window whose first and last bytes are the needle's before checking the whole needle |

**Panic.** One primitive raises every checked runtime panic that `lib/std`
raises with a category other than `explicit-panic`.

| Primitive | Signature | Why it is a primitive |
| --- | --- | --- |
| `panic` | `(category: string, message: string) -> never` | the prelude `panic` always has the category `explicit-panic`; this one names a [stable category](../lang/06-control-flow.md#r-flow.panic.known-categories), and an empty message shows none |

**Compiler-level.** The compiler lowers these at each use.

| Primitive | Why it is a primitive |
| --- | --- |
| `facts_of` | the compiler builds each call's facts value ([Function Facts](../lang/14-annotations.md#function-facts)) |
| `task_race_frame`, `task_all_frame` | the polling frames of `race!` and homogeneous task-list driving, which are compiler intrinsics ([`req.combinator.intrinsic`](../lang/11-requirements-and-suspension.md#r-req.combinator.intrinsic)) |
| `task_idle_hook` | `std.rt.wait.idle_hook(hook: fn() -> void)` installs the function a driver runs when every task waits on the host; the driver's loop is compiler-supplied |
| `fn_call`, `fn_mut_call` | the bodies of `Fn.call` and `FnMut.call_mut`: a call through a function value's code and environment, whose layout only the compiler knows ([`fn.trait.decl`](../lang/07-functions.md#r-fn.trait.decl), [`fn.trait.mut.decl`](../lang/07-functions.md#r-fn.trait.mut.decl)) |
| `ref_identity` | the identity of a reference's place, which `deep_equal` keys its visited pairs by; the checker reads it from the reference |
| `mem_ref_address` | the address of a borrowed place, used for scalar scratch storage and returned by `MembersRecord.id` for a member directory's static record ([`annot.structure.members.id`](../lang/14-annotations.md#r-annot.structure.members.id)) |
| `mem_keep` | a use of a value that an address in C's hands needs: the value is dropped after it, and only the compiler places drops |
| `caller_location`, `caller_args` | `Location::caller()` and `Location::caller_args()` in `std.meta`: the call site of the enclosing `@track_caller` function, which only the compiler knows ([`fn.caller.location`](../lang/07-functions.md#r-fn.caller.location)) |
| `descriptor_glue_mask` | the checked report's mask of a block descriptor's glue bits, which the compiler lays out |
| `step_sent`, `step_pick`, `task_step_frame` | a step's frame, the step instance's dispatcher over the suspending lifted closures, and the host's run of a frame in a step instance ([Steps](remote.md#steps)): the closures' numbers and code, which only the compiler knows, and a host operation |
| `step_foreign` | the trait of the first provider a step is called with that is not the entry point's own ([`std-remote.steps.run.providers`](remote.md#r-std-remote.steps.run.providers)): contexts and the entry's providers are laid out by the compiler |

**Runtime.** The memory intrinsics of `std.rt.memory` and its typed
memory are language tier, because the compiler knows them by name, so
[Memory Intrinsics](../lang/10-modules.md#memory-intrinsics) and
[Typed Memory](../lang/10-modules.md#typed-memory) define them.
They are `pub`, but only std may use a
[runtime module](../lang/10-modules.md#runtime-modules), so still no
program calls them.

**Host.** The host supplies these, for now.

| Primitive | Signature | Why it is a primitive |
| --- | --- | --- |
| `string_lower`, `string_upper` | `(text: string) -> string` | Unicode case mapping, which needs the Unicode tables |
| `map_hash_seed` in `std.rt` | `() -> u64` | a fresh map seed mixed from the run seed and a per-run counter ([`std-hash.map.seed-new`](hash.md#r-std-hash.map.seed-new)) |
| `step_mode` | `() -> u8` | how the host runs a step of `std.durable`: 0 in place, 1 in a step instance ([Steps](remote.md#steps)), 2 not at all, in a step instance ([`std-durable.step-do.nested`](durable.md#r-std-durable.step-do.nested)); only `std.durable` calls it |
| `snapshot_update` | `(text: string) -> bool` | the update run's side of [`snapshot`](testing.md#r-std-testing.snapshot.update): in an update run of an `it` test case it records `text` and the call's place and returns true, else it returns false; only `std.testing` calls it |
| `host_child` | `(process: i32, runs: bool) -> void` | tells the host that a child process which the program started itself runs, or was reaped; the host kills the groups that are left when the program ends; only `std.rt.process` calls it |
| `host_idle` | `(watch: i32) -> i64` | what the host has for a program that is about to wait for the system itself: 0 if something is there now, else the nanoseconds until its next deadline, or a negative number for none; the next delivery then writes to the open file `watch`, once; only `std.rt.reactor` calls it |
| `host_names` | `(name: string, to: i32) -> void` | has the host look up `name` on a thread of its own, write its addresses to the open file `to`, and close that; only `std.rt.names` calls it |
| `host_served` | `(asks: i32, at: usize, bytes: usize) -> i64` | gives a program of std's own the host calls of another instance, which it serves, and takes its replies; only `std.rt.served` calls it |
| `host_stop` | `(to: i32) -> void` | has the host close the open file `to` once the system asks the program to stop (SIGTERM), which then does not end the program; only `std.rt.names` calls it |
| `host_scope` | `(capability: string) -> string` | what the program may reach by calls of the host capability that std makes itself: `*` for everything, or `=` and the entries of its grant, a NUL before each; empty where the host keeps every call, as for a journal, a replay or a test case's directory. For `HD_SERVER_PORT` it is `=` and the variable's text, or empty if that isn't set. Only std's own providers call it, and they check each call against it |

**Test-runner hooks.** `std.testing` reaches the test runner through the
host capabilities `TestRunner` and `TestExecution`
([Runner Capabilities](testing.md#runner-capabilities)), so table rows,
timeouts, snapshot files, and property draws need no primitive.

**Operations.** One intrinsic method per primitive operation. `lib/std`
writes each once, mostly in a numeric-family implementation such as
`impl[N < Num] Add for N`
([`trait.target.numeric-family`](../lang/09-traits.md#r-trait.target.numeric-family)),
and the compiler specializes it for each type.

| Intrinsic method | Implemented for | Why it is a primitive |
| --- | --- | --- |
| `Add.add` | every number type | machine addition, with the integer overflow panic of a debug or test build |
| `Sub.sub` | every number type | machine subtraction, with the integer overflow panic of a debug or test build |
| `Mul.mul` | every number type | machine multiplication, with the integer overflow panic of a debug or test build |
| `Div.div` | every number type | truncating integer division with its panics, or IEEE 754 division |
| `Rem.rem` | every number type | the truncated remainder, with its panic, or the floating remainder |
| `Neg.neg` | the signed integer and floating-point types | machine negation; negating the minimum integer panics in a debug or test build |
| `BitAnd.bit_and` | every integer type | one machine instruction on the bits |
| `BitOr.bit_or` | every integer type | one machine instruction on the bits |
| `BitXor.bit_xor` | every integer type | one machine instruction on the bits |
| `Not.not` | every integer type | one machine instruction on the bits |
| `Shl.shl` | every integer type, with any unsigned integer count | a fixed-width shift, with the shift count panic |
| `Shr.shr` | every integer type, with any unsigned integer count | a fixed-width shift, arithmetic for a signed value, with the shift count panic |
| `Eq.eq` | every number type, `char`, and `bool` | compares the machine values; floats follow IEEE 754 |
| `PartialOrd.partial_cmp` | every number type and `char` | compares the machine values; a NaN operand is unordered |
| `Ord.cmp` | every integer type and `char` | compares the machine values |
| `sqrt` | `f32` and `f64` | the correctly rounded IEEE 754 square root, one machine instruction ([`std-num.float-sqrt`](num.md#r-std-num.float-sqrt)) |

`string`'s `Add`, `Eq`, `PartialOrd`, and `Ord` are not intrinsic: `lib/std`
writes them in hd.

> **Why.** Each primitive is a promise that every implementation must
> keep, and code that the compiler supplies cannot be read or tested as
> hd. A short explicit list keeps the rest of `lib/std` portable.

## Chapters

Each chapter is one unnumbered file named after its std module. The
Spec Tiers migration plan
added the files below, and it is complete. A new decided std module gets a
file of its own.

| File | Module | Rule ID prefix | Scope |
| --- | --- | --- | --- |
| [`testing.md`](testing.md) | `std.testing` | `std-testing` | what `it_each`, `it_prop`, and `it_prop_with` cases do when they run, property tests, the draw limit, derived `Arbitrary`, table-test rows, snapshot files, the `timeout` option, `hd_run!`, the runner capabilities |
| [`iter.md`](iter.md) | `std.iter` | `std-iter` | iterator adapters, including `skip`, `take_while`, `zip`, `chain`, `flat_map`, `any`, `all`, `find`, and `count`; what `collect` builds, `FromIterator` and its impls, `map` on a list or an optional |
| [`text.md`](text.md) | `std.text` | `std-text` | string methods above the intrinsics, including `lines` and `repeat`; `split_once`, `split_whitespace`, padding, and `count`; the `r` prefix |
| [`format.md`](format.md) | `std.format` | `std-format` | the text `debug` returns, `Debug` builders and layout, derived builder calls, `Debug` for the public std types |
| [`time.md`](time.md) | `std.time` | `std-time` | `Duration`, its suffixes, its arithmetic, and its `Display` text; `Timestamp + Duration`; the host trait `Clock`, `Timestamp`, `Instant`, `now`, and `sleep!`; the provider `ManualClock`; the UTC `Date`, RFC 3339 text, and `ParseTimeError`; the serialization opt-in of the time types |
| [`sync.md`](sync.md) | `std.sync` | `std-sync` | `Arc` and `Weak`, shared ownership across threads over atomic counts |
| [`thread.md`](thread.md) | `std.thread` | `std-thread` | `scope`, `Scope` and `Handle`: scoped threads on one heap |
| [`arena.md`](arena.md) | `std.arena` | `std-arena` | `Arena`: values of any types that live and die together |
| [`mem.md`](mem.md) | `std.mem` | `std-mem` | `replace`, `swap` and `take`: moving a value into or out of a place a reference reaches |
| [`simd.md`](simd.md) | `std.simd` | `std-simd` | `Simd` and `Mask`, the lane traits and their implementations, and every vector operation |
| [`task.md`](task.md) | `std.task` | `std-task` | `Layer` and `apply!`; retry, timeout, fallback, breaker and hedge policies; `TimedOut` and `CircuitOpen`; `map_join!` |
| [`ops.md`](ops.md) | `std.ops` | `std-ops` | the `Default` trait and its standard implementations |
| [`cmp.md`](cmp.md) | `std.cmp` | `std-cmp` | what derived `Eq`, `PartialOrd`, and `Ord` compare; tuple comparison; `clamp`; `Reverse` |
| [`hash.md`](hash.md) | `std.hash` | `std-hash` | what derived `Hash` hashes; tuple hashing; `DefaultHasher` and `hash_of`; the stable hasher `Fnv1a` |
| [`collections.md`](collections.md) | `std.collections` | `std-collections` | the `List` methods `view` and `chunks`, the `ListView` type, the `List` helpers such as `sorted_by_key`, `group_by`, and `windows`, the `Map` methods `contains_key`, `keys`, `values`, and `get_or_insert`, `counts`, `Set`, `Deque`, and `Heap` |
| [`console.md`](console.md) | `std.console` | `std-console` | `eprintln`, when host console output becomes visible, the host trait `ConsoleInput`, `read_line!` and `read_all!`, and `Stdin` with `stdin()` |
| [`contract.md`](contract.md) | `std.contract` | `std-contract` | the always-checked precondition helper `require` |
| [`convert.md`](convert.md) | `std.convert` | `std-convert` | explicit fallible conversions through `TryFrom` |
| [`host.md`](host.md) | `std.host` | `std-host` | the host traits `Env` and `Sys`, the helper `env`, the providers `ScriptedEnv` and `ScriptedSys`, `HostError`, and the rules every host operation follows |
| [`fs.md`](fs.md) | `std.fs` | `std-fs` | the host traits `FsRead` and `FsWrite`, `FsError`, `Entry`, the helpers `read_text!` and `write_text!`, `File` and `open!`, and the provider `MemoryFs` |
| [`io.md`](io.md) | `std.io` | `std-io` | the trait `Read` of byte sources read in chunks, `IoError`, `Cursor`, and `BufReader` with its `Lines` |
| [`path.md`](path.md) | `std.path` | `std-path` | the `Path` newtype |
| [`process.md`](process.md) | `std.process` | `std-process` | the `Display` text of `ProcessError`; `Eq` and `Debug` for `ExitCode` and `ProcessOutput`; the provider `ScriptedProcess`; child process inheritance, signal status, and cancellation |
| [`http.md`](http.md) | `std.http` | `std-http` | the host trait `Http`, request sending and checked `get!`, `Request`, `Response`, `Method`, `HttpError`, the provider `ScriptedHttp`, and the playground's `Http` |
| [`url.md`](url.md) | `std.url` | `std-url` | parsed absolute and relative URI references, decoded paths and encoded path identity |
| [`net.md`](net.md) | `std.net` | `std-net` | the host trait `Net` for DNS lookup, TCP, and UDP; the handles `TcpStream`, `TcpListener`, and `UdpSocket`; `Datagram` and `NetError` |
| [`random.md`](random.md) | `std.random` | `std-random` | the host trait `Random`, the provider `SeededRandom`, and the seeded generator `Rng` with `rng` |
| [`option.md`](option.md) | `std.option` | `std-option` | the methods `and_then`, `unwrap_or`, `ok_or`, `is_some`, `is_none`, and `expect` of `T?` |
| [`result.md`](result.md) | `std.result` | `std-result` | the methods `and_then`, `map_err`, `unwrap_or`, `map`, `ok`, `err`, `is_ok`, `is_err`, and `expect` of `Result[T, E]` |
| [`num.md`](num.md) | `std.num` | `std-num` | checked, wrapping, and saturating integer methods, `abs_diff`, and the bit counts on every integer type; `is_nan` and `is_finite`; integer parsing with `ParseNumberError`; float parsing; `to_fixed` and `to_precision` |
| [`complex.md`](complex.md) | `std.num` | `std-complex` | complex values with `f32` or `f64` components, arithmetic, scalar operations, methods and the imaginary suffix |
| [`bigint.md`](bigint.md) | `std.bigint` | `std-bigint` | whole numbers of any size: arithmetic, division, powers and divisors, bits, text in any base, conversions and the suffix `n` |
| [`error.md`](error.md) | `std.error` | `std-error` | the cause chain `chain`, what `root_cause` and `find` return, the boundary-safe `ErrorReport`, `report_of`, and `Result.context` with private error wrappers |
| [`encoding.md`](encoding.md) | `std.encoding`, `std.encoding.hex`, `std.encoding.base64` | `std-encoding` | hex and base64 text for bytes: `hex_encode`, `hex_decode`, the enum `Base64` with `encode` and `decode`, and `DecodeError` |
| [`crypto-rand.md`](crypto-rand.md) | `std.crypto.rand` | `std-crypto-rand` | Secure bytes from the default random provider |
| [`crypto-cipher.md`](crypto-cipher.md) | `std.crypto.cipher` | `std-crypto-cipher` | Generic GCM and CTR encryption modes |
| [`crypto-aes.md`](crypto-aes.md) | `std.crypto.aes` | `std-crypto-aes` | AES-128, AES-192 and AES-256 block encryption and decryption |
| [`crypto-sha512.md`](crypto-sha512.md) | `std.crypto.sha512` | `std-crypto-sha512` | Streaming SHA-512 and HMAC-SHA512 |
| [`compress.md`](compress.md) | `std.compress` | `std-compress` | DEFLATE data: `Format`, `CompressError`, `decompress` under the caller's size bound, and `Decompressor`, the decoder fed in pieces |
| [`archive.md`](archive.md) | `std.archive` | `std-archive` | Archives: `tar.Archive` and `tar.Builder`, tar streams read and written in order, `zip.Archive` read through its central directory and `zip.Writer`, and `unpack!` and `extract!` under a destination they never leave |
| [`crypto.md`](crypto.md) | `std.crypto`, `std.crypto.sha256` | `std-crypto` | `Digest` with constant-time equality; in `sha256`, the streaming `Sha256` with `Sha256::hmac`, and `sha256` |
| [`json.md`](json.md) | `std.encoding.json` | `std-json` | the untyped `Json` value, `Number`, `parse`, `JsonError`, `pretty`, and the `Display` text; JSON as a format over the serialization opt-in: `to_json`, `from_json`, `encode`, and `decode`; `decode_stream` over a `Read`, with `JsonStream` and `StreamError` |
| [`serde.md`](serde.md) | `std.encoding` | `std-serde` | the data model of `Serializer` and `Deserializer`, the calls of derived `Serialize` and `Deserialize`, and the standard implementations |
| [`cli.md`](cli.md) | `std.cli` | `std-cli` | the command line: the host trait `Args`, the helper `args`, the provider `ScriptedArgs`, and argument parsing for scripts: the `Cli` builder, `parse`, `parse_args`, `Parsed`, `CliError`, and `usage` |
| [`regex.md`](regex.md) | `std.regex` | `std-regex` | regular expressions in the RE2 subset: `Regex`, `is_match`, `find`, `Match`, and `RegexError` |
| [`remote.md`](remote.md) | `std.remote` | `std-remote` | the homes `per_request` and `home`, served functions `Call` and `action`, the HTTP adapters `http_transport` and `http_handler`, workers, and step instances |
| [`durable.md`](durable.md) | `std.durable` | `std-durable` | the steps of a durable run: `step_do!` |
| [`validate.md`](validate.md) | `std.validate` | `std-validate` | post-reader value validation, typed rule facts, structural paths, issue caps, and reader-selected path names |

## Test Provider Names

Each host trait has a test provider in its own module. The name's first
word says how the provider answers:

| Prefix | The provider | Providers |
| --- | --- | --- |
| `Scripted` | answers from data the test supplies | `ScriptedInput`, `ScriptedProcess`, `ScriptedHttp`, `ScriptedNet`, `ScriptedStream`, `ScriptedListener`, `ScriptedUdp`, `ScriptedArgs`, `ScriptedEnv`, `ScriptedSys` |
| `Memory` | keeps its state in memory, as a real host would | `MemoryFs`, `MemoryConsole` |
| `Manual` | holds a state that the test advances | `ManualClock` |
| `Seeded` | draws from a generator that a seed starts | `SeededRandom` |

## Glossary

This glossary lists the terms of the stdlib chapters. Each entry links to
the rule, or the section, that defines the term. The language terms are in
the [language glossary](../README.md#glossary).

| Term | Definition |
| --- | --- |
| **Debug builders** | The `DebugWriter` methods that describe a value as a struct, tuple, list, or map. See [Debug Builders](format.md#debug-builders). |
| **draw limit** | The per-case limit on draws from `Choices`; once it is spent, every draw returns its simplest value. See [`std-testing.limit`](testing.md#r-std-testing.limit). |
| **flag** | A command-line argument that `std.cli` reads as set or not set; it takes no value. See [`std-cli.parser.arg`](cli.md#r-std-cli.parser.arg). |
| **iterator adapters** | Methods of the prelude `Iterator[T]` that wrap an iterator in a new one, or drain it. See [Iterator Adapters](iter.md#iterator-adapters). |
| **option** | A command-line argument that `std.cli` reads with one value. See [`std-cli.parser.arg`](cli.md#r-std-cli.parser.arg). |
| **pad bits** | The low bits of the last base64 symbol that encode no byte; they are zero. See [`std-encoding.base64.encode.pad-bits`](encoding.md#r-std-encoding.base64.encode.pad-bits). |
| **padding** | The one or two `=` characters that end a base64 text. See [`std-encoding.base64.decode.padding`](encoding.md#r-std-encoding.base64.decode.padding). |
| **positional** | A command-line argument that is not a flag or an option; `std.cli` reads it by position. See [`std-cli.parser.arg`](cli.md#r-std-cli.parser.arg). |
| **request factory** | The function of a home that builds a root and a session for each incoming call record, or refuses it. See [Homes](remote.md#homes). |
| **served function** | A closure that a home serves as a remote object of the trait `Call`. See [Served Functions](remote.md#served-functions). |
| **property test** | A test case whose body runs on inputs drawn from a `Choices` source. See [Property Tests](testing.md#property-tests). |

## Rule IDs

1. A rule ID here starts with its file's prefix: `std-` and the module
   name.
2. A rule that moves here from a numbered chapter is retired there and
   keeps its tail under the new prefix. `module.testing.prop.debug`
   becomes `std-testing.prop.debug`.
3. The retired ID is deleted, as [Stability](../STYLE.md#stability)
   requires.

## Links Between Tiers

- A stdlib chapter may cite any language rule.
- A language chapter links here only from a Note or a See also, never from
  a numbered rule. No language rule depends on stdlib behavior.
- A moved heading is deleted, and every link to it is fixed when it moves.

## Conformance And Diagnostics

- A case's tier is the tier of its `specification` column in
  [`cases.tsv`](../conformance/cases.tsv). A path under `std/` is stdlib.
- Every diagnostic code stays in the [Diagnostics](../README.md#diagnostics)
  table, and every panic category stays in
  [Control Flow](../lang/06-control-flow.md). Each is a compiler check.
