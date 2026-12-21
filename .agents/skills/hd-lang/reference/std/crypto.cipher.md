# Module `std.crypto.cipher`

Authenticated encryption with AES-GCM, and AES counter mode.

[`Gcm`] encrypts and signs a message together: [`Gcm.seal`] returns the ciphertext
with a tag, and [`Gcm.open`] returns the message only when the tag is right, so a
changed or forged message is rejected. Use a fresh nonce for every message
under one key, and never repeat one: draw it with `rand.fill`. Associated
data is authenticated but not encrypted, for headers that must stay
readable. [`Ctr`] is plain counter mode, which hides content but does not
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

<a id="Gcm"></a>
## `Gcm`

```hd
pub struct Gcm[B < Block]:
    # private fields omitted
```

AES in Galois/Counter Mode: encryption with a built-in authentication tag.


`impl[B < Block] Gcm[B]`

<h3 id="Gcm.new"><code>pub fn new(block: B) -&gt; Result[Gcm[B], CipherError]</code></h3>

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

<h3 id="Gcm.with_nonce_size"><code>pub fn with_nonce_size(block: B, size: usize) -&gt; Result[Gcm[B], CipherError]</code></h3>

Returns a GCM with a nonce of `size` bytes and a 16-byte tag.

#### Errors

Returns `InvalidNonceSize` when `size` is zero.


<h3 id="Gcm.with_tag_size"><code>pub fn with_tag_size(block: B, size: usize) -&gt; Result[Gcm[B], CipherError]</code></h3>

Returns a GCM with a 12-byte nonce and a tag of `size` bytes, from 12 to 16.

#### Errors

Returns `InvalidTagSize` outside that range.


<h3 id="Gcm.nonce_size"><code>pub fn nonce_size(&amp;self) -&gt; usize</code></h3>

Returns the nonce length in bytes.


<h3 id="Gcm.overhead"><code>pub fn overhead(&amp;self) -&gt; usize</code></h3>

Returns how many bytes [`Gcm.seal`] adds to the message: the tag length.


<h3 id="Gcm.seal"><code>pub fn seal(&amp;self, nonce: List[u8], plaintext: List[u8], associated: List[u8]) -&gt; List[u8]</code></h3>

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

<h3 id="Gcm.open"><code>pub fn open(
    &amp;self,
    nonce: List[u8],
    sealed: List[u8],
    associated: List[u8],
) -&gt; Result[List[u8], CipherError]</code></h3>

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

<a id="Ctr"></a>
## `Ctr`

```hd
pub struct Ctr[B < Block]:
    # private fields omitted
```

AES counter mode: a stream cipher that XORs the data with a keystream.

It hides content but does not detect changes; use [`Gcm`] unless a format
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

`impl[B < Block] Ctr[B]`

<h3 id="Ctr.new"><code>pub fn new(block: B, iv: List[u8]) -&gt; *mut Ctr[B]</code></h3>

Starts counter mode with a full-width big-endian counter `iv`.

#### Panics

Panics when `iv` is not the cipher's block size.


<h3 id="Ctr.xor_key_stream"><code>pub fn xor_key_stream(*mut self, bytes: List[u8]) -&gt; List[u8]</code></h3>

XORs `bytes` with the next keystream bytes and returns the result.

The stream keeps its place between calls, so data can arrive in pieces.


<a id="CipherError"></a>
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


<a id="Block"></a>
## `Block`

```hd
pub trait Block:
    fn block_size(&self) -> usize
    fn encrypt_block(&self, bytes: &mut List[u8], offset: usize) -> void
```

A block cipher that [`Gcm`] and [`Ctr`] can run on; [`Aes`] is the one provided.


<h3 id="Block.block_size"><code>fn block_size(&amp;self) -&gt; usize</code></h3>

<h3 id="Block.encrypt_block"><code>fn encrypt_block(&amp;self, bytes: &amp;mut List[u8], offset: usize) -&gt; void</code></h3>

Reference: [std.crypto.cipher](https://herringtondarkholme.github.io/hd-lang/std/crypto/cipher.html)
