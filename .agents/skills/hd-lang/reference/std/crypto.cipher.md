# Module `std.crypto.cipher`

Authenticated encryption with AES-GCM, and AES counter mode.

`std.crypto.cipher.Gcm` encrypts and signs a message together: `std.crypto.cipher.Gcm.seal` returns the ciphertext
with a tag, and `std.crypto.cipher.Gcm.open` returns the message only when the tag is right, so a
changed or forged message is rejected. Use a fresh nonce for every message
under one key, and never repeat one: draw it with `rand.fill`. Associated
data is authenticated but not encrypted, for headers that must stay
readable. `std.crypto.cipher.Ctr` is plain counter mode, which hides content but does not
detect changes.

## Examples

```hd
use std.crypto.aes.Aes
use std.crypto.cipher.{CipherError, Gcm}

aes := Aes::new([for n in 0..16 => u8(n)]).unwrap()
gcm := Gcm::new(aes).unwrap()
nonce := [for _ in 0..12 => u8(1)]
sealed := gcm.seal(nonce.clone(), "secret".to_utf8(), [])
assert_equal(gcm.open(nonce.clone(), sealed.clone(), []).unwrap(), "secret".to_utf8())
let mut bad = sealed.clone()
bad[0] = bad[0] ^ 1
assert_equal(gcm.open(nonce, bad, []), .Err(CipherError.AuthenticationFailed))
```

## `Gcm`

```hd
pub struct Gcm[B < Block]:
    # private fields omitted
```

AES in Galois/Counter Mode: encryption with a built-in authentication tag.


### `Gcm.new`

```hd
pub fn new(block: B) -> Result[Gcm[B], CipherError]
```

Returns a GCM with the standard 12-byte nonce and 16-byte tag.

#### Errors

Returns `InvalidBlockSize` when the cipher does not use 16-byte blocks.

#### Examples

```hd
use std.crypto.aes.Aes
use std.crypto.cipher.Gcm

gcm := Gcm::new(Aes::new([for _ in 0..16 => u8(0)]).unwrap()).unwrap()
assert_equal(gcm.nonce_size(), 12)
assert_equal(gcm.overhead(), 16)
```

### `Gcm.with_nonce_size`

```hd
pub fn with_nonce_size(block: B, size: usize) -> Result[Gcm[B], CipherError]
```

Returns a GCM with a nonce of `size` bytes and a 16-byte tag.

#### Errors

Returns `InvalidNonceSize` when `size` is zero.


### `Gcm.with_tag_size`

```hd
pub fn with_tag_size(block: B, size: usize) -> Result[Gcm[B], CipherError]
```

Returns a GCM with a 12-byte nonce and a tag of `size` bytes, from 12 to 16.

#### Errors

Returns `InvalidTagSize` outside that range.


### `Gcm.nonce_size`

```hd
pub fn nonce_size(&self) -> usize
```

Returns the nonce length in bytes.


### `Gcm.overhead`

```hd
pub fn overhead(&self) -> usize
```

Returns how many bytes `std.crypto.cipher.Gcm.seal` adds to the message: the tag length.


### `Gcm.seal`

```hd
pub fn seal(&self, nonce: List[u8], plaintext: List[u8], associated: List[u8]) -> List[u8]
```

Encrypts `plaintext` and returns the ciphertext followed by its tag.

`associated` is data that is authenticated but sent in the clear; pass
`[]` for none. The same nonce must never be used twice with one key.

#### Panics

Panics when `nonce` is not the nonce size.

#### Examples

```hd
use std.crypto.aes.Aes
use std.crypto.cipher.Gcm

gcm := Gcm::new(Aes::new([for _ in 0..16 => u8(7)]).unwrap()).unwrap()
nonce := [for _ in 0..12 => u8(2)]
sealed := gcm.seal(nonce, "hello".to_utf8(), "header".to_utf8())
assert_equal(sealed.len(), 5 + 16)
```

### `Gcm.open`

```hd
pub fn open(
    &self,
    nonce: List[u8],
    sealed: List[u8],
    associated: List[u8],
) -> Result[List[u8], CipherError]
```

Checks the tag and returns the decrypted message.

Authentication is checked before any plaintext is produced. Pass the
same `nonce` and `associated` data used to seal.

#### Errors

Returns `CipherError.AuthenticationFailed` when the message, tag, nonce
or associated data was changed, or the key is wrong.

#### Examples

```hd
use std.crypto.aes.Aes
use std.crypto.cipher.{CipherError, Gcm}

gcm := Gcm::new(Aes::new([for _ in 0..16 => u8(7)]).unwrap()).unwrap()
nonce := [for _ in 0..12 => u8(2)]
sealed := gcm.seal(nonce.clone(), "hello".to_utf8(), "h".to_utf8())
assert_equal(gcm.open(nonce.clone(), sealed.clone(), "h".to_utf8()).unwrap(), "hello".to_utf8())
assert_equal(gcm.open(nonce, sealed, "x".to_utf8()), .Err(CipherError.AuthenticationFailed))
```

## `Ctr`

```hd
pub struct Ctr[B < Block]:
    # private fields omitted
```

AES counter mode: a stream cipher that XORs the data with a keystream.

It hides content but does not detect changes; use `std.crypto.cipher.Gcm` unless a format
needs CTR. Encrypting and decrypting are the same operation.

### Examples

```hd
use std.crypto.aes.Aes
use std.crypto.cipher.Ctr

aes := Aes::new([for _ in 0..16 => u8(1)]).unwrap()
iv := [for _ in 0..16 => u8(0)]
encrypt := Ctr::new(aes, iv.clone())
cipher_text := encrypt.xor_key_stream("stream".to_utf8())
decrypt := Ctr::new(Aes::new([for _ in 0..16 => u8(1)]).unwrap(), iv)
assert_equal(decrypt.xor_key_stream(cipher_text), "stream".to_utf8())
```

### `Ctr.new`

```hd
pub fn new(block: B, iv: List[u8]) -> *mut Ctr[B]
```

Starts counter mode with a full-width big-endian counter `iv`.

#### Panics

Panics when `iv` is not the cipher's block size.


### `Ctr.xor_key_stream`

```hd
pub fn xor_key_stream(*mut self, bytes: List[u8]) -> List[u8]
```

XORs `bytes` with the next keystream bytes and returns the result.

The stream keeps its place between calls, so data can arrive in pieces.


## `CipherError`

```hd
@error
pub enum CipherError:
    @error("GCM requires a 16-byte block cipher; got $size")
    InvalidBlockSize(size: usize)
    @error("GCM nonce size must be positive; got $size")
    InvalidNonceSize(size: usize)
    @error("GCM tag size must be between 12 and 16 bytes; got $size")
    InvalidTagSize(size: usize)
    @error("GCM authentication failed")
    AuthenticationFailed
```

Why a GCM setup was rejected, or why a message did not authenticate.

`AuthenticationFailed` means the message, its tag, the nonce, the key or the
associated data is wrong. Treat it as a forgery.


- `impl Display for CipherError`
- `impl Error for CipherError`
- `impl Debug for CipherError` (derived)
- `impl Eq for CipherError` (derived)

## `Block`

```hd
pub trait Block:
    fn block_size(&self) -> usize
    fn encrypt_block(&self, bytes: &mut List[u8], offset: usize) -> void
```

A block cipher that `std.crypto.cipher.Gcm` and `std.crypto.cipher.Ctr` can run on; `std.crypto.aes.Aes` is the one provided.
