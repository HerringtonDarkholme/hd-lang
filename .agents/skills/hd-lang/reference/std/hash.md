# Module `std.hash`

Hashing: `Hash`, `Hasher`, `DefaultHasher`, and checksums.

<a id="Fnv1a"></a>
## `Fnv1a`

```hd
pub struct Fnv1a:
    # private fields omitted
```

A hasher computing 64-bit FNV-1a over the bytes written to it. Its
digests never change, so a program may persist them.

`impl Fnv1a`

<h3 id="Fnv1a.new"><code>pub fn new() -&gt; Fnv1a</code></h3>

Returns a fresh hasher value whose state is the FNV offset basis.

<h3 id="Fnv1a.finish"><code>pub fn finish(self) -&gt; u64</code></h3>

The FNV-1a hash of the bytes written so far.

<a id="DefaultHasher"></a>
## `DefaultHasher`

```hd
pub struct DefaultHasher:
    # private fields omitted
```

The standard hasher. For one hd toolchain it gives the same digest for the
same bytes in every run, replay and platform; its algorithm may change
between toolchain versions, so do not persist a digest. Use `Fnv1a` for a
digest that never changes.

`impl DefaultHasher`

<h3 id="DefaultHasher.new"><code>pub fn new() -&gt; DefaultHasher</code></h3>

Returns a fresh hasher value, with no bytes written.

<h3 id="DefaultHasher.finish"><code>pub fn finish(self) -&gt; u64</code></h3>

The digest of the bytes written so far.

<a id="hash_of"></a>
## `hash_of`

```hd
pub fn hash_of[T < Hash](value: T) -> u64
```

`value`'s hash under a fresh `DefaultHasher`.

<a id="crc32"></a>
## `crc32`

```hd
pub fn crc32(bytes: &List[u8], start: u32 = 0) -> u32
```

The CRC-32 of `bytes`, continuing from `start`: gzip's, zip's and PNG's checksum. `crc32(&b, crc32(&a))` equals `crc32(&(a + b))`.

<a id="adler32"></a>
## `adler32`

```hd
pub fn adler32(bytes: &List[u8], start: u32 = 1) -> u32
```

The Adler-32 of `bytes`, continuing from `start`: zlib's checksum. `adler32(&b, adler32(&a))` equals `adler32(&(a + b))`.

## Traits

- [`Hash`](https://herringtondarkholme.github.io/hd-lang/std/core.html#Hash): A type whose values write their hash bytes to a `Hasher`; a map key needs it with `Eq`.
- [`Hasher`](https://herringtondarkholme.github.io/hd-lang/std/core.html#Hasher): A sink that hashes the bytes written to it; its methods change it through `&mut self`.

Reference: [std.hash](https://herringtondarkholme.github.io/hd-lang/std/hash.html)
