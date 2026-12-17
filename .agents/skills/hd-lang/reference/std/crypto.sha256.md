# Module `std.crypto.sha256`

The SHA-256 hash of bytes, per FIPS 180-4.

## Structs

- [`Sha256`](#Sha256): A SHA-256 computation fed in pieces: `update` adds bytes and `finish` returns the digest.

## Functions

- [`sha256`](#sha256): The 32-byte SHA-256 digest of `bytes`, as FIPS 180-4 defines it.

<a id="sha256"></a>
## `sha256`

```hd
pub fn sha256(bytes: &List[u8]) -> Digest
```

The 32-byte SHA-256 digest of `bytes`, as FIPS 180-4 defines it.
See [std-crypto.sha256](../../../spec/std/crypto.md#r-std-crypto.sha256).

<a id="Sha256"></a>
## `Sha256`

```hd
pub struct Sha256:
    # private fields omitted
```

A SHA-256 computation fed in pieces: `update` adds bytes and `finish` returns the digest.
See [std-crypto.sha256.decl-struct](../../../spec/std/crypto.md#r-std-crypto.sha256.decl-struct).

<a id="Sha256.new"></a>
### `Sha256.new`

```hd
pub fn new() -> *mut Sha256
```

Returns a hasher that has seen no bytes, a new object that `update` changes.
See [std-crypto.sha256.new-ref](../../../spec/std/crypto.md#r-std-crypto.sha256.new-ref).

<a id="Sha256.hmac"></a>
### `Sha256.hmac`

```hd
pub fn hmac(key: List[u8]) -> *mut Sha256
```

Returns a hasher whose `finish` gives HMAC-SHA256 of the message under `key`.
See [std-crypto.hmac-ref](../../../spec/std/crypto.md#r-std-crypto.hmac-ref).

<a id="Sha256.update"></a>
### `Sha256.update`

```hd
pub fn update(*mut self, bytes: &List[u8]) -> *mut Sha256
```

Adds `bytes` to the message and returns the hasher, so calls chain.
See [std-crypto.sha256.update-ref](../../../spec/std/crypto.md#r-std-crypto.sha256.update-ref).

<a id="Sha256.finish"></a>
### `Sha256.finish`

```hd
pub fn finish(&self) -> Digest
```

Returns the digest of every byte added so far, or the HMAC-SHA256 under the key of `hmac`. The hasher is unchanged, so it can take more bytes.
See [std-crypto.sha256.finish](../../../spec/std/crypto.md#r-std-crypto.sha256.finish).

Reference: [std.crypto.sha256](spec/std/crypto.md)
