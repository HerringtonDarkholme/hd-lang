# Module `std.crypto.cipher`

Authenticated encryption over AES: AES-GCM.

<a id="Gcm"></a>
## `Gcm`

```hd
pub struct Gcm[B < Block]:
    # private fields omitted
```

Galois/Counter Mode with a fixed nonce size and authentication tag size.
See [std-crypto-cipher.gcm](spec/std/crypto-cipher.md#r-std-crypto-cipher.gcm).

`impl Gcm`

<h3 id="Gcm.new"><code>pub fn new(block: B) -&gt; Result[Gcm[B], CipherError]</code></h3>

Uses 12-byte nonces and 16-byte tags, as Go's NewGCM does.
See [std-crypto-cipher.gcm.new](spec/std/crypto-cipher.md#r-std-crypto-cipher.gcm.new).

<h3 id="Gcm.with_nonce_size"><code>pub fn with_nonce_size(block: B, size: usize) -&gt; Result[Gcm[B], CipherError]</code></h3>

Uses the given positive nonce size and 16-byte tags.
See [std-crypto-cipher.gcm.nonce](spec/std/crypto-cipher.md#r-std-crypto-cipher.gcm.nonce).

<h3 id="Gcm.with_tag_size"><code>pub fn with_tag_size(block: B, size: usize) -&gt; Result[Gcm[B], CipherError]</code></h3>

Uses 12-byte nonces and tags between 12 and 16 bytes.
See [std-crypto-cipher.gcm.tag](spec/std/crypto-cipher.md#r-std-crypto-cipher.gcm.tag).

<h3 id="Gcm.nonce_size"><code>pub fn nonce_size(&amp;self) -&gt; usize</code></h3>

The nonce size selected at construction.
See [std-crypto-cipher.gcm.nonce-size](spec/std/crypto-cipher.md#r-std-crypto-cipher.gcm.nonce-size).

<h3 id="Gcm.overhead"><code>pub fn overhead(&amp;self) -&gt; usize</code></h3>

The number of authentication bytes appended by seal.
See [std-crypto-cipher.gcm.overhead](spec/std/crypto-cipher.md#r-std-crypto-cipher.gcm.overhead).

<h3 id="Gcm.seal"><code>pub fn seal(&amp;self, nonce: List[u8], plaintext: List[u8], associated: List[u8]) -&gt; List[u8]</code></h3>

Encrypts plaintext and appends its authentication tag.
See [std-crypto-cipher.gcm.seal](spec/std/crypto-cipher.md#r-std-crypto-cipher.gcm.seal).

<h3 id="Gcm.open"><code>pub fn open(
    &amp;self,
    nonce: List[u8],
    sealed: List[u8],
    associated: List[u8],
) -&gt; Result[List[u8], CipherError]</code></h3>

Authenticates before allocating or decrypting any plaintext.
See [std-crypto-cipher.gcm.open](spec/std/crypto-cipher.md#r-std-crypto-cipher.gcm.open).

<a id="Ctr"></a>
## `Ctr`

```hd
pub struct Ctr[B < Block]:
    # private fields omitted
```

Counter mode, retaining unused keystream bytes across calls.
See [std-crypto-cipher.ctr](spec/std/crypto-cipher.md#r-std-crypto-cipher.ctr).

`impl Ctr`

<h3 id="Ctr.new"><code>pub fn new(block: B, iv: List[u8]) -&gt; *mut Ctr[B]</code></h3>

Starts with the given full-width big-endian counter.
See [std-crypto-cipher.ctr.new](spec/std/crypto-cipher.md#r-std-crypto-cipher.ctr.new).

<h3 id="Ctr.xor_key_stream"><code>pub fn xor_key_stream(*mut self, bytes: List[u8]) -&gt; List[u8]</code></h3>

XORs the next keystream bytes with input and advances the stream.
See [std-crypto-cipher.ctr.xor](spec/std/crypto-cipher.md#r-std-crypto-cipher.ctr.xor).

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
See [std-crypto-cipher.error](spec/std/crypto-cipher.md#r-std-crypto-cipher.error).

<a id="Block"></a>
## `Block`

```hd
pub trait Block:
    fn block_size(&self) -> usize
    fn encrypt_block(&self, bytes: &mut List[u8], offset: usize) -> void
```

An immutable block cipher writing into caller-provided storage.
See [std-crypto-cipher.block](spec/std/crypto-cipher.md#r-std-crypto-cipher.block).

Reference: [std.crypto.cipher](spec/std/crypto-cipher.md)
