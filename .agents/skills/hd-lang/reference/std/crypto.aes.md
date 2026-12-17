# Module `std.crypto.aes`

The AES block cipher, in constant time.

## Structs

- [`Aes`](#Aes): An immutable expanded AES key for encryption and decryption.

## Enums

- [`AesError`](#AesError): Why an AES key was rejected.

<a id="AesError"></a>
## `AesError`

```hd
pub enum AesError:
    InvalidKeyLength(length: usize)
```

Why an AES key was rejected.
See [std-crypto-aes.key-error](../../../spec/std/crypto-aes.md#r-std-crypto-aes.key-error).

<a id="Aes"></a>
## `Aes`

```hd
pub struct Aes:
    # private fields omitted
```

An immutable expanded AES key for encryption and decryption.
See [std-crypto-aes.type](../../../spec/std/crypto-aes.md#r-std-crypto-aes.type).

<a id="Aes.new"></a>
### `Aes.new`

```hd
pub fn new(key: List[u8]) -> Result[Aes, AesError]
```

Expands a 16-, 24-, or 32-byte AES key.
See [std-crypto-aes.new](../../../spec/std/crypto-aes.md#r-std-crypto-aes.new).

<a id="Aes.block_size"></a>
### `Aes.block_size`

```hd
pub fn block_size(&self) -> usize
```

AES always processes 16-byte blocks.
See [std-crypto-aes.block-size](../../../spec/std/crypto-aes.md#r-std-crypto-aes.block-size).

<a id="Aes.encrypt_block"></a>
### `Aes.encrypt_block`

```hd
pub fn encrypt_block(&self, block: List[u8]) -> List[u8]
```

Encrypts one block, returning a new 16-byte list.
See [std-crypto-aes.encrypt](../../../spec/std/crypto-aes.md#r-std-crypto-aes.encrypt).

<a id="Aes.encrypt_block_into"></a>
### `Aes.encrypt_block_into`

```hd
pub fn encrypt_block_into(&self, block: &mut List[u8], offset: usize) -> void
```

Encrypts sixteen bytes in a caller buffer, starting at offset.
See [std-crypto-aes.encrypt-into](../../../spec/std/crypto-aes.md#r-std-crypto-aes.encrypt-into).

<a id="Aes.decrypt_block"></a>
### `Aes.decrypt_block`

```hd
pub fn decrypt_block(&self, block: List[u8]) -> List[u8]
```

Decrypts one block, returning a new 16-byte list.
See [std-crypto-aes.decrypt](../../../spec/std/crypto-aes.md#r-std-crypto-aes.decrypt).

Reference: [std.crypto.aes](spec/std/crypto-aes.md)
