# Module `std.crypto.cipher`

Authenticated encryption over AES: AES-GCM.

## Structs

- [`Gcm`](#Gcm): Galois/Counter Mode with a fixed nonce size and authentication tag size.
- [`Ctr`](#Ctr): Counter mode, retaining unused keystream bytes across calls.

## Enums

- [`CipherError`](#CipherError): A rejected GCM configuration, or a message that did not authenticate.

## Traits

- [`Block`](#Block): An immutable block cipher writing into caller-provided storage.

<a id="Block"></a>
## `Block`

```hd
pub trait Block:
    fn block_size(&self) -> usize
    fn encrypt_block(&self, bytes: &mut List[u8], offset: usize) -> void
```

An immutable block cipher writing into caller-provided storage.
See [std-crypto-cipher.block](../../../spec/std/crypto-cipher.md#r-std-crypto-cipher.block).

<a id="CipherError"></a>
## `CipherError`

```hd
pub enum CipherError:
    InvalidBlockSize(size: usize)
    InvalidNonceSize(size: usize)
    InvalidTagSize(size: usize)
    AuthenticationFailed
```

A rejected GCM configuration, or a message that did not authenticate.
See [std-crypto-cipher.error](../../../spec/std/crypto-cipher.md#r-std-crypto-cipher.error).

<a id="Gcm"></a>
## `Gcm`

```hd
pub struct Gcm[B < Block]:
    # private fields omitted
```

Galois/Counter Mode with a fixed nonce size and authentication tag size.
See [std-crypto-cipher.gcm](../../../spec/std/crypto-cipher.md#r-std-crypto-cipher.gcm).

<a id="Gcm.new"></a>
### `Gcm.new`

```hd
pub fn new(block: B) -> Result[Gcm[B], CipherError]
```

Uses 12-byte nonces and 16-byte tags, as Go's NewGCM does.
See [std-crypto-cipher.gcm.new](../../../spec/std/crypto-cipher.md#r-std-crypto-cipher.gcm.new).

<a id="Gcm.with_nonce_size"></a>
### `Gcm.with_nonce_size`

```hd
pub fn with_nonce_size(block: B, size: usize) -> Result[Gcm[B], CipherError]
```

Uses the given positive nonce size and 16-byte tags.
See [std-crypto-cipher.gcm.nonce](../../../spec/std/crypto-cipher.md#r-std-crypto-cipher.gcm.nonce).

<a id="Gcm.with_tag_size"></a>
### `Gcm.with_tag_size`

```hd
pub fn with_tag_size(block: B, size: usize) -> Result[Gcm[B], CipherError]
```

Uses 12-byte nonces and tags between 12 and 16 bytes.
See [std-crypto-cipher.gcm.tag](../../../spec/std/crypto-cipher.md#r-std-crypto-cipher.gcm.tag).

<a id="Gcm.nonce_size"></a>
### `Gcm.nonce_size`

```hd
pub fn nonce_size(&self) -> usize
```

The nonce size selected at construction.
See [std-crypto-cipher.gcm.nonce-size](../../../spec/std/crypto-cipher.md#r-std-crypto-cipher.gcm.nonce-size).

<a id="Gcm.overhead"></a>
### `Gcm.overhead`

```hd
pub fn overhead(&self) -> usize
```

The number of authentication bytes appended by seal.
See [std-crypto-cipher.gcm.overhead](../../../spec/std/crypto-cipher.md#r-std-crypto-cipher.gcm.overhead).

<a id="Gcm.seal"></a>
### `Gcm.seal`

```hd
pub fn seal(&self, nonce: List[u8], plaintext: List[u8], associated: List[u8]) -> List[u8]
```

Encrypts plaintext and appends its authentication tag.
See [std-crypto-cipher.gcm.seal](../../../spec/std/crypto-cipher.md#r-std-crypto-cipher.gcm.seal).

<a id="Gcm.open"></a>
### `Gcm.open`

```hd
pub fn open(
    &self,
    nonce: List[u8],
    sealed: List[u8],
    associated: List[u8],
) -> Result[List[u8], CipherError]
```

Authenticates before allocating or decrypting any plaintext.
See [std-crypto-cipher.gcm.open](../../../spec/std/crypto-cipher.md#r-std-crypto-cipher.gcm.open).

<a id="Ctr"></a>
## `Ctr`

```hd
pub struct Ctr[B < Block]:
    # private fields omitted
```

Counter mode, retaining unused keystream bytes across calls.
See [std-crypto-cipher.ctr](../../../spec/std/crypto-cipher.md#r-std-crypto-cipher.ctr).

<a id="Ctr.new"></a>
### `Ctr.new`

```hd
pub fn new(block: B, iv: List[u8]) -> *mut Ctr[B]
```

Starts with the given full-width big-endian counter.
See [std-crypto-cipher.ctr.new](../../../spec/std/crypto-cipher.md#r-std-crypto-cipher.ctr.new).

<a id="Ctr.xor_key_stream"></a>
### `Ctr.xor_key_stream`

```hd
pub fn xor_key_stream(*mut self, bytes: List[u8]) -> List[u8]
```

XORs the next keystream bytes with input and advances the stream.
See [std-crypto-cipher.ctr.xor](../../../spec/std/crypto-cipher.md#r-std-crypto-cipher.ctr.xor).

Reference: [std.crypto.cipher](spec/std/crypto-cipher.md)
