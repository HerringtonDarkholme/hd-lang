# Module `std.crypto.md5`

The MD5 digest of bytes, per RFC 1321.

## Structs

- [`Md5`](#Md5): An MD5 computation fed in pieces: `update` adds bytes and `finish` returns the digest.

## Functions

- [`md5`](#md5): The 16-byte MD5 (RFC 1321) digest of `bytes`.

<a id="md5"></a>
## `md5`

```hd
pub fn md5(bytes: &List[u8]) -> Digest
```

The 16-byte MD5 (RFC 1321) digest of `bytes`. Not for security: MD5 is broken for collisions.
See [std-crypto.md5](../../../spec/std/crypto.md#r-std-crypto.md5).

<a id="Md5"></a>
## `Md5`

```hd
pub struct Md5:
    # private fields omitted
```

An MD5 computation fed in pieces: `update` adds bytes and `finish` returns the digest.
See [std-crypto.md5.hasher](../../../spec/std/crypto.md#r-std-crypto.md5.hasher).

<a id="Md5.new"></a>
### `Md5.new`

```hd
pub fn new() -> *mut Md5
```

Returns a hasher that has seen no bytes, a new object that `update` changes.
See [std-crypto.md5.hasher](../../../spec/std/crypto.md#r-std-crypto.md5.hasher).

<a id="Md5.update"></a>
### `Md5.update`

```hd
pub fn update(*mut self, bytes: &List[u8]) -> *mut Md5
```

Adds `bytes` to the message and returns the hasher, so calls chain.
See [std-crypto.md5.hasher](../../../spec/std/crypto.md#r-std-crypto.md5.hasher).

<a id="Md5.finish"></a>
### `Md5.finish`

```hd
pub fn finish(&self) -> Digest
```

Returns the digest of every byte added so far. The hasher is unchanged, so it can take more bytes.
See [std-crypto.md5.hasher](../../../spec/std/crypto.md#r-std-crypto.md5.hasher).

Reference: [std.crypto.md5](spec/std/crypto.md)
