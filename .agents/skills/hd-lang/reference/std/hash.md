# Module `std.hash`

Hashing and checksums: [`Hash`] for map keys, hashers, and CRC-32 and
Adler-32.

A type is usable as a `Map` key or `Set` item when it implements `Eq` and
`Hash`; derive both with `@derive(Eq, Hash)`. A [`Hasher`] is the sink that
`Hash` feeds bytes to. [`DefaultHasher`] is the fast, general one, with the
same digest for the same bytes on one toolchain but not across toolchain
versions. [`Fnv1a`] has digests that never change, so use it when a hash is
stored or sent. [`hash_of`] hashes one value. [`crc32`] and [`adler32`] are the
checksums of gzip, zip, PNG and zlib. None of these are secure; use
`std.crypto` for that.

Most programs only derive `Hash`, and use `crc32` when a file format asks
for it.

## Examples

```hd
use std.hash.{Fnv1a, Hasher, crc32, hash_of}

assert_equal(hash_of("a"), hash_of("a"))
let mut hasher = Fnv1a::new()
hasher.write_str("hello")
assert_equal(hasher.finish(), 0xa430d84680aabd0b)
assert_equal(crc32(&[u8(49), 50, 51]), 0x884863d2)
```

<a id="Fnv1a"></a>
## `Fnv1a`

```hd
pub struct Fnv1a:
    # private fields omitted
```

A 64-bit FNV-1a hasher whose digests never change.

Use it when a hash is stored, sent over a network, or compared between
programs. It is simple and fast on short keys, but it is not secure and is
easy to make collide on purpose.

### Examples

```hd
use std.hash.{Fnv1a, Hasher}

let mut hasher = Fnv1a::new()
hasher.write_str("hello")
assert_equal(hasher.finish(), 0xa430d84680aabd0b)
```

`impl Fnv1a`

<h3 id="Fnv1a.new"><code>pub fn new() -&gt; Fnv1a</code></h3>

Returns a fresh hasher with no bytes written.


<h3 id="Fnv1a.finish"><code>pub fn finish(self) -&gt; u64</code></h3>

Returns the hash of the bytes written so far.


<a id="DefaultHasher"></a>
## `DefaultHasher`

```hd
pub struct DefaultHasher:
    # private fields omitted
```

The standard hasher, fast for general use.

Its digest is the same for the same bytes in every run and on every platform
for one toolchain. The algorithm may change between toolchain versions, so
do not persist a digest. Use [`Fnv1a`] when you need one that never changes.

### Examples

```hd
use std.hash.{DefaultHasher, Hasher}

let mut first = DefaultHasher::new()
first.write_u32(7)
let mut second = DefaultHasher::new()
second.write_u32(7)
assert_equal(first.finish(), second.finish())
```

`impl DefaultHasher`

<h3 id="DefaultHasher.new"><code>pub fn new() -&gt; DefaultHasher</code></h3>

Returns a fresh hasher value, with no bytes written.

<h3 id="DefaultHasher.finish"><code>pub fn finish(self) -&gt; u64</code></h3>

Returns the hash of the bytes written so far.


<a id="hash_of"></a>
## `hash_of`

```hd
pub fn hash_of[T < Hash](value: T) -> u64
```

Returns the hash of `value` under a fresh [`DefaultHasher`].

Equal values hash alike. The digest is stable within one toolchain, so do
not store it; use [`Fnv1a`] for that.

### Examples

```hd
use std.hash.hash_of

assert_equal(hash_of("a"), hash_of("a"))
assert(hash_of("a") != hash_of("b"))
assert_equal(hash_of([1, 2]), hash_of([1, 2]))
```

<a id="crc32"></a>
## `crc32`

```hd
pub fn crc32(bytes: &List[u8], start: u32 = 0) -> u32
```

Returns the CRC-32 of `bytes`: the checksum of gzip, zip and PNG.

Pass the previous result as `start` to continue over more data, so
`crc32(&b, crc32(&a))` equals the checksum of `a` then `b`. It detects
accidental corruption, not tampering.

### Examples

```hd
use std.hash.crc32

data := [u8(49), 50, 51]
assert_equal(crc32(&data), 0x884863d2)
assert_equal(crc32(&[u8(51)], crc32(&[u8(49), 50])), crc32(&data))
assert_equal(crc32(&[]), 0)
```

<a id="adler32"></a>
## `adler32`

```hd
pub fn adler32(bytes: &List[u8], start: u32 = 1) -> u32
```

Returns the Adler-32 of `bytes`: the checksum of zlib.

Pass the previous result as `start` to continue over more data. It is faster
than CRC-32 and weaker on short input.

### Examples

```hd
use std.hash.adler32

data := [u8(49), 50, 51]
assert_equal(adler32(&data), 0x012d0097)
assert_equal(adler32(&[u8(51)], adler32(&[u8(49), 50])), adler32(&data))
assert_equal(adler32(&[]), 1)
```

## Traits

- [`Hash`](https://herringtondarkholme.github.io/hd-lang/std/core/trait.Hash.html): A type whose values write their hash bytes to a `Hasher`; a map key needs it with `Eq`.
- [`Hasher`](https://herringtondarkholme.github.io/hd-lang/std/core/trait.Hasher.html): A sink that hashes the bytes written to it; its methods change it through `&mut self`.

Reference: [std.hash](https://herringtondarkholme.github.io/hd-lang/std/hash.html)
