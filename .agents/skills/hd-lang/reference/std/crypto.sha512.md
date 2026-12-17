# Module `std.crypto.sha512`

The SHA-512 hash of bytes, per FIPS 180-4.

## Structs

- [`Sha512`](#Sha512): A SHA-512 computation that accepts its message in chunks.

## Functions

- [`sha512`](#sha512): The 64-byte SHA-512 digest of bytes, as FIPS 180-4 defines it.

<a id="sha512"></a>
## `sha512`

```hd
pub fn sha512(bytes: &List[u8]) -> Digest
```

The 64-byte SHA-512 digest of bytes, as FIPS 180-4 defines it.
See [std-crypto-sha512.hash](../../../spec/std/crypto-sha512.md#r-std-crypto-sha512.hash).

<a id="Sha512"></a>
## `Sha512`

```hd
pub struct Sha512:
    # private fields omitted
```

A SHA-512 computation that accepts its message in chunks.
See [std-crypto-sha512.streaming](../../../spec/std/crypto-sha512.md#r-std-crypto-sha512.streaming).

<a id="Sha512.new"></a>
### `Sha512.new`

```hd
pub fn new() -> *mut Sha512
```

Returns a fresh SHA-512 computation.
See [std-crypto-sha512.new](../../../spec/std/crypto-sha512.md#r-std-crypto-sha512.new).

<a id="Sha512.hmac"></a>
### `Sha512.hmac`

```hd
pub fn hmac(key: List[u8]) -> *mut Sha512
```

Returns a fresh HMAC-SHA512 computation under key.
See [std-crypto-sha512.hmac](../../../spec/std/crypto-sha512.md#r-std-crypto-sha512.hmac).

<a id="Sha512.update"></a>
### `Sha512.update`

```hd
pub fn update(*mut self, bytes: &List[u8]) -> *mut Sha512
```

Adds bytes to the message and returns the same hasher.
See [std-crypto-sha512.update](../../../spec/std/crypto-sha512.md#r-std-crypto-sha512.update).

<a id="Sha512.finish"></a>
### `Sha512.finish`

```hd
pub fn finish(&self) -> Digest
```

Returns the digest so far, leaving the hasher available for more input.
See [std-crypto-sha512.finish](../../../spec/std/crypto-sha512.md#r-std-crypto-sha512.finish).

Reference: [std.crypto.sha512](spec/std/crypto-sha512.md)
