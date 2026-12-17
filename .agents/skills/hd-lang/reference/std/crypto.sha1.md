# Module `std.crypto.sha1`

The SHA-1 digest of bytes, per FIPS 180-4.

## Structs

- [`Sha1`](#Sha1): A SHA-1 computation fed in pieces: `update` adds bytes and `finish` returns the digest.

## Functions

- [`sha1`](#sha1): The 20-byte SHA-1 (FIPS 180-4) digest of `bytes`.

<a id="sha1"></a>
## `sha1`

```hd
pub fn sha1(bytes: &List[u8]) -> Digest
```

The 20-byte SHA-1 (FIPS 180-4) digest of `bytes`. Not for security: SHA-1 is broken for collisions.
See [std-crypto.sha1](../../../spec/std/crypto.md#r-std-crypto.sha1).

<a id="Sha1"></a>
## `Sha1`

```hd
pub struct Sha1:
    # private fields omitted
```

A SHA-1 computation fed in pieces: `update` adds bytes and `finish` returns the digest.
See [std-crypto.sha1.hasher](../../../spec/std/crypto.md#r-std-crypto.sha1.hasher).

<a id="Sha1.new"></a>
### `Sha1.new`

```hd
pub fn new() -> *mut Sha1
```

Returns a hasher that has seen no bytes, a new object that `update` changes.
See [std-crypto.sha1.hasher](../../../spec/std/crypto.md#r-std-crypto.sha1.hasher).

<a id="Sha1.update"></a>
### `Sha1.update`

```hd
pub fn update(*mut self, bytes: &List[u8]) -> *mut Sha1
```

Adds `bytes` to the message and returns the hasher, so calls chain.
See [std-crypto.sha1.hasher](../../../spec/std/crypto.md#r-std-crypto.sha1.hasher).

<a id="Sha1.finish"></a>
### `Sha1.finish`

```hd
pub fn finish(&self) -> Digest
```

Returns the digest of every byte added so far. The hasher is unchanged, so it can take more bytes.
See [std-crypto.sha1.hasher](../../../spec/std/crypto.md#r-std-crypto.sha1.hasher).

Reference: [std.crypto.sha1](spec/std/crypto.md)
