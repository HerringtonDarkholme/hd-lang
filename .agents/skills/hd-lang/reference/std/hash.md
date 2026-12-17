# Module `std.hash`

Hashing: `Hash`, `Hasher`, `DefaultHasher`, and checksums.

## Structs

- [`Fnv1a`](#Fnv1a): A hasher computing 64-bit FNV-1a over the bytes written to it.
- [`DefaultHasher`](#DefaultHasher): The standard hasher.

## Traits

- [`Hash`](spec/std/hash.md): A type whose values write their hash bytes to a `Hasher`; a map key needs it with `Eq`.
- [`Hasher`](spec/std/hash.md): A sink that hashes the bytes written to it; its methods change it through `&mut self`.

## Functions

- [`hash_of`](#hash_of): `value`'s hash under a fresh `DefaultHasher`.
- [`crc32`](#crc32): The CRC-32 of `bytes`, continuing from `start`: gzip's, zip's and PNG's checksum.
- [`adler32`](#adler32): The Adler-32 of `bytes`, continuing from `start`: zlib's checksum.

<a id="Fnv1a"></a>
## `Fnv1a`

```hd
pub struct Fnv1a:
    # private fields omitted
```

A hasher computing 64-bit FNV-1a over the bytes written to it. Its
digests never change, so a program may persist them.
See [std-hash.fnv1a.declarations](spec/std/hash.md#r-std-hash.fnv1a.declarations).

<a id="Fnv1a.new"></a>
### `Fnv1a.new`

```hd
pub fn new() -> Fnv1a
```

Returns a fresh hasher value whose state is the FNV offset basis.
See [std-hash.fnv1a.new-value](spec/std/hash.md#r-std-hash.fnv1a.new-value).

<a id="Fnv1a.finish"></a>
### `Fnv1a.finish`

```hd
pub fn finish(self) -> u64
```

The FNV-1a hash of the bytes written so far.
See [std-hash.fnv1a.finish](spec/std/hash.md#r-std-hash.fnv1a.finish).

<a id="hash_of"></a>
## `hash_of`

```hd
pub fn hash_of[T < Hash](value: T) -> u64
```

`value`'s hash under a fresh `DefaultHasher`.
See [std-hash.hash-of-local](spec/std/hash.md#r-std-hash.hash-of-local).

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
See [std-hash.default.declarations](spec/std/hash.md#r-std-hash.default.declarations).

<a id="DefaultHasher.new"></a>
### `DefaultHasher.new`

```hd
pub fn new() -> DefaultHasher
```

Returns a fresh hasher value, with no bytes written.
See [std-hash.default.new-empty](spec/std/hash.md#r-std-hash.default.new-empty).

<a id="DefaultHasher.finish"></a>
### `DefaultHasher.finish`

```hd
pub fn finish(self) -> u64
```

The digest of the bytes written so far.
See [std-hash.default.finish-digest](spec/std/hash.md#r-std-hash.default.finish-digest).

<a id="crc32"></a>
## `crc32`

```hd
pub fn crc32(bytes: &List[u8], start: u32 = 0) -> u32
```

The CRC-32 of `bytes`, continuing from `start`: gzip's, zip's and PNG's checksum. `crc32(&b, crc32(&a))` equals `crc32(&(a + b))`.
See [std-hash.crc32.value](spec/std/hash.md#r-std-hash.crc32.value).

<a id="adler32"></a>
## `adler32`

```hd
pub fn adler32(bytes: &List[u8], start: u32 = 1) -> u32
```

The Adler-32 of `bytes`, continuing from `start`: zlib's checksum. `adler32(&b, adler32(&a))` equals `adler32(&(a + b))`.
See [std-hash.adler32.value](spec/std/hash.md#r-std-hash.adler32.value).

Reference: [std.hash](spec/std/hash.md)
